//! The validators of the SHACL Core constraint components.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::{Check, Run, Sink};
use crate::ir::{Constraint, ConstraintKind, RangeOp, Shape, ShapeId};
use crate::literal;
use crate::path::Path;
use crate::rdf::{NamedNode, Term, TermSet};
use crate::report::ValidationResult;
use crate::vocab::{rdf, rdfs, sh};

/// What a validator needs to know about the constraint it is checking.
pub(super) struct Context<'c> {
    pub shape_id: ShapeId,
    pub shape: &'c Shape,
    pub constraint: &'c Constraint,
    /// Position of the constraint in its shape.
    pub index: usize,
    pub focus: &'c Term,
    pub values: &'c TermSet,
}

/// For `sh:uniqueValuesFor`: target nodes grouped by their values for the
/// listed properties.
pub(super) type UniqueIndex = HashMap<Vec<Vec<String>>, Vec<Term>>;

impl Run<'_> {
    /// Validates the value nodes against one constraint.
    ///
    /// The validators are split in two functions so that the ones that
    /// recurse into other shapes have a small stack frame: nesting depth is
    /// bounded by `Options::max_depth`, and each level should cost little.
    pub(super) fn execute(&mut self, cx: &Context<'_>, sink: &mut Sink<'_>) -> Check {
        if cx.constraint.kind.refers_to_shapes() {
            self.execute_shape_based(cx, sink)
        } else if cx.constraint.kind.runs_query() {
            self.execute_query(cx, sink)
        } else if cx.constraint.kind.evaluates_expression() {
            self.execute_expression(cx, sink)
        } else {
            self.execute_local(cx, sink);
            Ok(())
        }
    }

    /// Validators that check value nodes against other shapes. Each one is
    /// its own small function, because these are the frames that pile up
    /// when shapes nest.
    fn execute_shape_based(&mut self, cx: &Context<'_>, sink: &mut Sink<'_>) -> Check {
        use ConstraintKind as K;
        match &cx.constraint.kind {
            K::Node(shape) => self.each_value_conforms(cx, sink, *shape, false, true),
            K::Not(shape) => self.each_value_conforms(cx, sink, *shape, true, false),
            K::And(shapes) => {
                self.each_value_counts(cx, sink, shapes, false, true, |n| n == shapes.len())
            }
            K::Or(shapes) => self.each_value_counts(cx, sink, shapes, false, true, |n| n > 0),
            K::Xone(shapes) => self.each_value_counts(cx, sink, shapes, true, false, |n| n == 1),
            K::Property(shape) => self.property(cx, sink, *shape),
            K::SomeValue(shape) => self.some_value(cx, sink, *shape),
            K::MemberShape(shape) => self.member_shape(cx, sink, *shape),
            K::QualifiedMin {
                shape,
                count,
                siblings,
            } => {
                if self.qualified_count(*shape, siblings, cx.values, false)? < *count {
                    self.report(cx, sink, None);
                }
                Ok(())
            }
            K::QualifiedMax {
                shape,
                count,
                siblings,
            } => {
                if self.qualified_count(*shape, siblings, cx.values, true)? > *count {
                    self.report(cx, sink, None);
                }
                Ok(())
            }
            K::Reifier { shape, required } => self.reifier(cx, sink, *shape, *required),
            K::UniqueValuesFor(properties) => self.unique_values_for(cx, sink, properties),
            // Everything else is handled by `execute_local`.
            _ => Ok(()),
        }
    }

    /// A result for this constraint, with or without a value.
    fn report(&self, cx: &Context<'_>, sink: &mut Sink<'_>, value: Option<&Term>) {
        self.report_detailed(cx, sink, value, Vec::new());
    }

    /// A result with nested results that explain it.
    fn report_detailed(
        &self,
        cx: &Context<'_>,
        sink: &mut Sink<'_>,
        value: Option<&Term>,
        details: Vec<ValidationResult>,
    ) {
        self.emit(
            sink,
            cx.shape,
            cx.constraint,
            cx.focus,
            value,
            None,
            details,
        );
    }

    /// `sh:node` (`expected` true) and `sh:not` (`expected` false): one
    /// result per value node whose conformance differs from `expected`.
    fn each_value_conforms(
        &mut self,
        cx: &Context<'_>,
        sink: &mut Sink<'_>,
        shape: ShapeId,
        negative: bool,
        expected: bool,
    ) -> Check {
        for v in cx.values {
            if self.conforms(shape, v, negative)? != expected {
                // Only a node that fails to conform has something to explain.
                let details = if expected {
                    self.details(sink, shape, v)
                } else {
                    Vec::new()
                };
                self.report_detailed(cx, sink, Some(v), details);
            }
        }
        Ok(())
    }

    /// `sh:and`, `sh:or`, `sh:xone`: one result per value node for which the
    /// number of conforming member shapes is not acceptable.
    ///
    /// Every member is checked even after the outcome is known: a failure in
    /// any member has to surface.
    fn each_value_counts(
        &mut self,
        cx: &Context<'_>,
        sink: &mut Sink<'_>,
        shapes: &[ShapeId],
        negative: bool,
        explain: bool,
        acceptable: impl Fn(usize) -> bool,
    ) -> Check {
        for v in cx.values {
            if !acceptable(self.count_conforming(shapes, v, negative)?) {
                // For sh:and and sh:or, the members the value does not
                // conform to are the explanation.
                let mut details = Vec::new();
                if explain && sink.collecting() {
                    for shape in shapes {
                        if !self.conforms(*shape, v, negative)? {
                            details.extend(self.details(sink, *shape, v));
                        }
                    }
                }
                self.report_detailed(cx, sink, Some(v), details);
            }
        }
        Ok(())
    }

    /// `sh:property`. Not a conformance check: the results of the property
    /// shape are results of this validation.
    fn property(&mut self, cx: &Context<'_>, sink: &mut Sink<'_>, shape: ShapeId) -> Check {
        for v in cx.values {
            self.validate_shape(shape, v, sink)?;
            if sink.done() {
                break;
            }
        }
        Ok(())
    }

    /// `sh:someValue`. A failure only counts if no value node conforms.
    fn some_value(&mut self, cx: &Context<'_>, sink: &mut Sink<'_>, shape: ShapeId) -> Check {
        let mut failure = None;
        for v in cx.values {
            match self.conforms(shape, v, false) {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(f) => {
                    failure.get_or_insert(f);
                }
            }
        }
        match failure {
            Some(failure) => Err(failure),
            None => {
                let mut details = Vec::new();
                for v in cx.values {
                    details.extend(self.details(sink, shape, v));
                }
                self.report_detailed(cx, sink, None, details);
                Ok(())
            }
        }
    }

    /// `sh:memberShape`: each value node must be a list whose members conform.
    fn member_shape(&mut self, cx: &Context<'_>, sink: &mut Sink<'_>, shape: ShapeId) -> Check {
        for v in cx.values {
            let mut conforming = false;
            let mut details = Vec::new();
            if let Some(members) = self.data.list(v) {
                conforming = true;
                for member in &members {
                    if !self.conforms(shape, member, false)? {
                        conforming = false;
                        details = self.details(sink, shape, member);
                        break;
                    }
                }
            }
            if !conforming {
                self.report_detailed(cx, sink, Some(v), details);
            }
        }
        Ok(())
    }

    /// `sh:reifierShape`: every reifier of the triple (focus, path, value)
    /// must conform, and with `sh:reificationRequired` there must be one.
    fn reifier(
        &mut self,
        cx: &Context<'_>,
        sink: &mut Sink<'_>,
        shape: ShapeId,
        required: bool,
    ) -> Check {
        let Some(Path::Predicate(predicate)) = &cx.shape.path else {
            return Ok(());
        };
        for v in cx.values {
            let reifiers = self.data.reifiers(cx.focus, predicate, v);
            for reifier in &reifiers {
                if !self.conforms(shape, reifier, false)? {
                    let details = self.details(sink, shape, reifier);
                    self.report_detailed(cx, sink, Some(v), details);
                }
            }
            if required && reifiers.is_empty() {
                self.report(cx, sink, Some(v));
            }
        }
        Ok(())
    }

    /// `sh:uniqueValuesFor`: no other target node of the shape may have the
    /// same values for the listed properties.
    fn unique_values_for(
        &mut self,
        cx: &Context<'_>,
        sink: &mut Sink<'_>,
        properties: &[NamedNode],
    ) -> Check {
        let index = self.unique_index(cx, properties)?;
        for v in cx.values {
            let key = self.unique_key(v, properties);
            if key.iter().all(Vec::is_empty) {
                continue;
            }
            let duplicated = index
                .get(&key)
                .is_some_and(|nodes| nodes.iter().any(|n| n != v));
            if duplicated {
                self.report(cx, sink, None);
            }
        }
        Ok(())
    }

    /// Validators that only look at the value nodes and the data graph.
    #[inline(never)]
    fn execute_local(&mut self, cx: &Context<'_>, sink: &mut Sink<'_>) {
        use ConstraintKind as K;
        // A result for this constraint, with or without a value.
        let report = |run: &Self, sink: &mut Sink<'_>, value: Option<&Term>| {
            run.emit(
                sink,
                cx.shape,
                cx.constraint,
                cx.focus,
                value,
                None,
                Vec::new(),
            );
        };
        // The common case: one result per value node that fails a test.
        macro_rules! each_value {
            (|$v:ident| $ok:expr) => {
                for $v in cx.values {
                    if !$ok {
                        report(self, sink, Some($v));
                    }
                }
            };
        }

        match &cx.constraint.kind {
            K::Class(classes) => {
                each_value!(|v| !v.is_literal() && classes.iter().any(|c| self.is_instance_of(v, c)))
            }
            K::Datatype(datatypes) => each_value!(|v| match v {
                Term::Literal(l) => {
                    datatypes
                        .iter()
                        .any(|d| d.as_str() == l.datatype().as_str())
                        && !literal::is_ill_typed(l)
                }
                _ => false,
            }),
            K::NodeKind(kinds) => each_value!(|v| kinds.matches(v)),

            K::MinCount(n) => {
                if (cx.values.len() as i128) < *n {
                    report(self, sink, None);
                }
            }
            K::MaxCount(n) => {
                if (cx.values.len() as i128) > *n {
                    report(self, sink, None);
                }
            }

            K::Range(op, bound) => each_value!(|v| {
                let order = literal::compare(bound, v);
                match op {
                    RangeOp::MinExclusive => order == Some(Ordering::Less),
                    RangeOp::MinInclusive => {
                        matches!(order, Some(Ordering::Less | Ordering::Equal))
                    }
                    RangeOp::MaxExclusive => order == Some(Ordering::Greater),
                    RangeOp::MaxInclusive => {
                        matches!(order, Some(Ordering::Greater | Ordering::Equal))
                    }
                }
            }),

            K::MinLength(n) => {
                each_value!(
                    |v| literal::str_value(v).is_some_and(|s| s.chars().count() as i128 >= *n)
                )
            }
            K::MaxLength(n) => {
                each_value!(
                    |v| literal::str_value(v).is_some_and(|s| s.chars().count() as i128 <= *n)
                )
            }
            K::Pattern(regex) => {
                each_value!(|v| literal::str_value(v).is_some_and(|s| regex.is_match(s)))
            }
            K::SingleLine(active) => {
                if *active {
                    each_value!(|v| match v {
                        Term::Literal(l) => !l
                            .value()
                            .contains(['\u{000A}', '\u{000B}', '\u{000C}', '\u{000D}']),
                        _ => true,
                    });
                }
            }
            K::LanguageIn(ranges) => each_value!(|v| match v {
                Term::Literal(l) => l
                    .language()
                    .is_some_and(|tag| ranges.iter().any(|r| literal::lang_matches(tag, r))),
                _ => false,
            }),
            K::UniqueLang(active) => {
                if *active {
                    // Language tag plus base direction, in order of first use.
                    let mut counts: Vec<(String, usize)> = Vec::new();
                    for v in cx.values {
                        let Term::Literal(l) = v else { continue };
                        let Some(language) = l.language() else {
                            continue;
                        };
                        let key = match l.direction() {
                            Some(direction) => {
                                format!("{}--{direction}", language.to_ascii_lowercase())
                            }
                            None => language.to_ascii_lowercase(),
                        };
                        match counts.iter_mut().find(|(k, _)| *k == key) {
                            Some((_, n)) => *n += 1,
                            None => counts.push((key, 1)),
                        }
                    }
                    for _ in counts.iter().filter(|(_, n)| *n > 1) {
                        report(self, sink, None);
                    }
                }
            }

            K::MinListLength(n) => each_value!(|v| self
                .data
                .list(v)
                .is_some_and(|members| members.len() as i128 >= *n)),
            K::MaxListLength(n) => each_value!(|v| self
                .data
                .list(v)
                .is_some_and(|members| members.len() as i128 <= *n)),
            K::UniqueMembers(active) => each_value!(|v| self.data.list(v).is_some_and(|members| {
                !*active || members.iter().collect::<HashSet<_>>().len() == members.len()
            })),

            K::Equals(path) => {
                let others = path.eval(self.data, cx.focus);
                each_value!(|v| others.contains(v));
                for other in &others {
                    if !cx.values.contains(other) {
                        report(self, sink, Some(other));
                    }
                }
            }
            K::Disjoint(path) => {
                let others = path.eval(self.data, cx.focus);
                each_value!(|v| !others.contains(v));
            }
            K::SubsetOf(path) => {
                let others = path.eval(self.data, cx.focus);
                each_value!(|v| others.contains(v));
            }
            K::LessThan(path) | K::LessThanOrEquals(path) => {
                let or_equal = matches!(cx.constraint.kind, K::LessThanOrEquals(_));
                let others = path.eval(self.data, cx.focus);
                // One result per failing pair, as the definition says.
                for v in cx.values {
                    for other in &others {
                        let ok = match literal::compare(v, other) {
                            Some(Ordering::Less) => true,
                            Some(Ordering::Equal) => or_equal,
                            _ => false,
                        };
                        if !ok {
                            report(self, sink, Some(v));
                        }
                    }
                }
            }

            K::Closed {
                by_types,
                allowed,
                ignored,
            } => {
                for v in cx.values {
                    let from_types = by_types.then(|| self.properties_by_types(v));
                    for (predicate, object) in self.data.outgoing(v) {
                        let permitted = ignored.contains(&predicate)
                            || match &from_types {
                                Some(set) => {
                                    predicate.as_str() == rdf::TYPE || set.contains(&predicate)
                                }
                                None => allowed.contains(&predicate),
                            };
                        if !permitted {
                            self.emit(
                                sink,
                                cx.shape,
                                cx.constraint,
                                cx.focus,
                                Some(&object),
                                Some(Path::Predicate(predicate)),
                                Vec::new(),
                            );
                        }
                    }
                }
            }
            K::HasValue(term) => {
                if !cx.values.contains(term) {
                    report(self, sink, None);
                }
            }
            K::In(members) => each_value!(|v| members.contains(v)),
            K::RootClass(classes) => each_value!(|v| v.is_named_node() && {
                let supers = self.superclasses(v);
                classes.iter().any(|c| supers.contains(c))
            }),
            // Everything else is handled by `execute_shape_based`,
            // `execute_query` or `execute_expression`.
            _ => {}
        }
    }

    /// How many of `shapes` the node conforms to.
    fn count_conforming(
        &mut self,
        shapes: &[ShapeId],
        node: &Term,
        negative: bool,
    ) -> Check<usize> {
        let mut count = 0;
        for shape in shapes {
            if self.conforms(*shape, node, negative)? {
                count += 1;
            }
        }
        Ok(count)
    }

    /// The number of value nodes that conform to a qualified value shape and
    /// to none of its sibling shapes.
    fn qualified_count(
        &mut self,
        shape: ShapeId,
        siblings: &[ShapeId],
        values: &TermSet,
        negative: bool,
    ) -> Check<i128> {
        let mut count = 0;
        for v in values {
            if self.conforms(shape, v, negative)? && self.count_conforming(siblings, v, true)? == 0
            {
                count += 1;
            }
        }
        Ok(count)
    }

    /// The properties `sh:closed sh:ByTypes` allows for a node: those declared
    /// by the node's types, walking up the class hierarchy and through
    /// `sh:targetClass` and `sh:node` in the shapes graph.
    fn properties_by_types(&self, node: &Term) -> HashSet<NamedNode> {
        let graph = &self.shapes.graph;
        let mut found = HashSet::new();
        let mut seen = HashSet::new();
        let mut queue = self.data.types(node);
        while let Some(current) = queue.pop() {
            if !seen.insert(current.clone()) {
                continue;
            }
            for property_shape in graph.objects(&current, sh::PROPERTY) {
                for path in graph.objects(&property_shape, sh::PATH) {
                    if let Term::NamedNode(predicate) = path {
                        found.insert(predicate);
                    }
                }
            }
            let types = graph.types(&current);
            if types.iter().any(|t| self.shapes.class_types.contains(t)) {
                queue.extend(graph.objects(&current, rdfs::SUB_CLASS_OF));
                queue.extend(graph.subjects(sh::TARGET_CLASS, &current));
            }
            if types
                .iter()
                .any(|t| self.shapes.node_shape_types.contains(t))
            {
                queue.extend(graph.objects(&current, sh::NODE));
            }
        }
        found
    }

    fn unique_key(&self, node: &Term, properties: &[NamedNode]) -> Vec<Vec<String>> {
        properties
            .iter()
            .map(|p| {
                let mut values: Vec<String> = self
                    .data
                    .objects(node, p.as_str())
                    .iter()
                    .map(Term::to_string)
                    .collect();
                values.sort();
                values
            })
            .collect()
    }

    /// The target nodes of the constraint's shape, grouped by their values
    /// for `properties`. The targets are used even when the focus node was
    /// reached some other way, as the definition requires.
    fn unique_index(
        &mut self,
        cx: &Context<'_>,
        properties: &[NamedNode],
    ) -> Check<Rc<UniqueIndex>> {
        let cache_key = (cx.shape_id, cx.index);
        if let Some(index) = self.unique_values.get(&cache_key) {
            return Ok(index.clone());
        }
        let mut index = UniqueIndex::new();
        for target in self.targets(cx.shape_id)?.iter() {
            index
                .entry(self.unique_key(target, properties))
                .or_default()
                .push(target.clone());
        }
        let index = Rc::new(index);
        self.unique_values.insert(cache_key, index.clone());
        Ok(index)
    }
}
