//! Compiles a shapes graph into the immutable model in [`crate::ir`].
//!
//! Every node that is a shape by the SHACL definition is compiled, whether or
//! not anything refers to it. Syntax errors do not abort compilation: they
//! are recorded on the shape and become a failure when the shape is used.

mod expr;
mod rules;
mod sparql;

use std::collections::{HashMap, HashSet};

use regex::RegexBuilder;

use crate::ir::{
    Compiled, Constraint, ConstraintKind, Expr, FunctionIndex, NodeKinds, Problem, RangeOp, Shape,
    ShapeId, Target,
};
use crate::literal;
use crate::path::Path;
use crate::rdf::{Graph, Literal, NamedNode, Term, TermSet, is_iri, named};
use crate::vocab::{rdf, rdfs, sh};

/// Predicates that declare a target in the shapes graph.
const TARGET_PREDICATES: [&str; 5] = [
    sh::TARGET_NODE,
    sh::TARGET_CLASS,
    sh::TARGET_SUBJECTS_OF,
    sh::TARGET_OBJECTS_OF,
    sh::TARGET_WHERE,
];

/// The parameters of the SHACL Core constraint components.
const PARAMETERS: [&str; 47] = [
    sh::CLASS,
    sh::DATATYPE,
    sh::NODE_KIND,
    sh::MIN_COUNT,
    sh::MAX_COUNT,
    sh::MIN_EXCLUSIVE,
    sh::MIN_INCLUSIVE,
    sh::MAX_EXCLUSIVE,
    sh::MAX_INCLUSIVE,
    sh::MIN_LENGTH,
    sh::MAX_LENGTH,
    sh::PATTERN,
    sh::FLAGS,
    sh::SINGLE_LINE,
    sh::LANGUAGE_IN,
    sh::UNIQUE_LANG,
    sh::MEMBER_SHAPE,
    sh::MIN_LIST_LENGTH,
    sh::MAX_LIST_LENGTH,
    sh::UNIQUE_MEMBERS,
    sh::EQUALS,
    sh::DISJOINT,
    sh::SUBSET_OF,
    sh::LESS_THAN,
    sh::LESS_THAN_OR_EQUALS,
    sh::NOT,
    sh::AND,
    sh::OR,
    sh::XONE,
    sh::NODE,
    sh::PROPERTY,
    sh::SOME_VALUE,
    sh::QUALIFIED_VALUE_SHAPE,
    sh::QUALIFIED_MIN_COUNT,
    sh::QUALIFIED_MAX_COUNT,
    sh::QUALIFIED_VALUE_SHAPES_DISJOINT,
    sh::REIFIER_SHAPE,
    sh::REIFICATION_REQUIRED,
    sh::CLOSED,
    sh::IGNORED_PROPERTIES,
    sh::HAS_VALUE,
    sh::IN,
    sh::ROOT_CLASS,
    sh::UNIQUE_VALUES_FOR,
    sh::CONDITION,
    sh::EXPRESSION,
    sh::NODE_BY_EXPRESSION,
];

/// Parameters whose value is a shape.
const SHAPE_PARAMETERS: [&str; 9] = [
    sh::NODE,
    sh::PROPERTY,
    sh::NOT,
    sh::QUALIFIED_VALUE_SHAPE,
    sh::MEMBER_SHAPE,
    sh::REIFIER_SHAPE,
    sh::SOME_VALUE,
    sh::CONDITION,
    sh::TARGET_WHERE,
];

/// Parameters whose value is a list of shapes.
const SHAPE_LIST_PARAMETERS: [&str; 3] = [sh::AND, sh::OR, sh::XONE];

/// Shape properties that belong to parts of SHACL 1.2 that are not
/// implemented. A shape that uses one is reported as unsupported rather than
/// validated as if the property were absent.
const UNSUPPORTED: [(&str, &str); 1] = [(sh::TARGET, "custom targets (sh:target)")];

/// The roots and everything declared as a subclass of them, transitively.
fn subclasses(graph: &Graph, roots: &[&str]) -> HashSet<Term> {
    let mut found: HashSet<Term> = HashSet::new();
    let mut queue: Vec<Term> = roots.iter().map(|r| Term::NamedNode(named(r))).collect();
    while let Some(class) = queue.pop() {
        if found.insert(class.clone()) {
            queue.extend(graph.subjects(rdfs::SUB_CLASS_OF, &class));
        }
    }
    found
}

fn is_node(term: &Term) -> bool {
    matches!(term, Term::NamedNode(_) | Term::BlankNode(_))
}

fn local(iri: &str) -> String {
    match iri.strip_prefix(sh::NS) {
        Some(name) => format!("sh:{name}"),
        None => format!("<{iri}>"),
    }
}

/// Compiles `graph`.
pub(crate) fn compile(graph: &Graph) -> Compiled {
    let node_shape_types = subclasses(graph, &[sh::NODE_SHAPE, sh::SHAPE_CLASS]);
    let property_shape_types = subclasses(graph, &[sh::PROPERTY_SHAPE]);
    let class_types = subclasses(graph, &[rdfs::CLASS, sh::SHAPE_CLASS]);

    // The rules. A rule can have conditions, which does not make it a shape.
    let rule_nodes = rules::rule_nodes(graph);
    let is_rule: HashSet<&Term> = rule_nodes.iter().collect();

    // Every node that is a shape according to the SHACL definition.
    let mut nodes = TermSet::new();
    for class in node_shape_types.iter().chain(&property_shape_types) {
        nodes.extend(graph.subjects(rdf::TYPE, class));
    }
    for predicate in TARGET_PREDICATES.iter().chain(&PARAMETERS) {
        nodes.extend(
            graph
                .with_predicate(predicate)
                .into_iter()
                .map(|(s, _)| s)
                .filter(|s| *predicate != sh::CONDITION || !is_rule.contains(s)),
        );
    }
    // A node that has rules is a shape: its targets are their focus nodes.
    nodes.extend(graph.with_predicate(sh::RULE).into_iter().map(|(s, _)| s));
    // The parameters of SHACL-SPARQL: sh:sparql, and those of the constraint
    // components declared in the shapes graph itself.
    let (function_index, function_declarations) = expr::declarations(graph);
    let prefixes = sparql::Prefixes::new(graph, &function_index.declared);
    let components = sparql::components(graph, &prefixes);
    let custom_parameters = components
        .iter()
        .flat_map(|c| c.parameters.iter().map(|p| p.path.as_str()));
    for predicate in std::iter::once(sh::SPARQL).chain(custom_parameters) {
        nodes.extend(graph.with_predicate(predicate).into_iter().map(|(s, _)| s));
    }
    for predicate in SHAPE_PARAMETERS.iter().chain(&expr::SHAPE_PARAMETERS) {
        nodes.extend(
            graph
                .with_predicate(predicate)
                .into_iter()
                .map(|(_, o)| o)
                .filter(is_node),
        );
    }
    // A blank node at sh:nodeByExpression is an expression; an IRI is the
    // shape itself.
    nodes.extend(
        graph
            .with_predicate(sh::NODE_BY_EXPRESSION)
            .into_iter()
            .map(|(_, o)| o)
            .filter(Term::is_named_node),
    );
    for predicate in SHAPE_LIST_PARAMETERS {
        for (_, list) in graph.with_predicate(predicate) {
            nodes.extend(
                graph
                    .list(&list)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(is_node),
            );
        }
    }
    // A stable order, so reports do not depend on index internals.
    let mut nodes: Vec<Term> = nodes.iter().cloned().collect();
    nodes.sort_by_cached_key(|n| (n.is_blank_node(), n.to_string()));
    let by_node: HashMap<Term, ShapeId> = nodes
        .iter()
        .enumerate()
        .map(|(id, node)| (node.clone(), id))
        .collect();

    let context = Context {
        graph,
        by_node: &by_node,
        node_shape_types: &node_shape_types,
        property_shape_types: &property_shape_types,
        class_types: &class_types,
        prefixes: &prefixes,
        components: &components,
        functions: &function_index,
    };
    let shapes: Vec<Shape> = nodes.iter().map(|node| context.shape(node)).collect();
    let functions = context.expressions().functions(function_declarations);
    let (rules, rule_sets) = rules::compile(&context, &rule_nodes);
    let entailment = sparql::sorted(
        graph
            .with_predicate(sh::ENTAILMENT)
            .into_iter()
            .map(|(_, regime)| regime)
            .collect::<TermSet>()
            .into_iter()
            .collect(),
    );

    // What path values expressions need to find derived values.
    let mut derived: HashMap<NamedNode, Vec<ShapeId>> = HashMap::new();
    let mut parents: Vec<Vec<ShapeId>> = vec![Vec::new(); shapes.len()];
    for (id, shape) in shapes.iter().enumerate() {
        if let Some(Path::Predicate(predicate)) = &shape.path {
            if shape.values.is_some() || shape.default_value.is_some() {
                derived.entry(predicate.clone()).or_default().push(id);
            }
        }
        for constraint in &shape.constraints {
            if let ConstraintKind::Property(child) = constraint.kind {
                if !parents[child].contains(&id) {
                    parents[child].push(id);
                }
            }
        }
    }
    Compiled {
        graph: graph.clone(),
        shapes,
        by_node,
        class_types,
        node_shape_types,
        functions,
        function_index,
        derived,
        parents,
        rules,
        rule_sets,
        entailment,
    }
}

/// Compiles a node expression of an already compiled shapes graph.
pub(crate) fn expression(compiled: &Compiled, node: &Term) -> Result<Expr, Problem> {
    let prefixes = sparql::Prefixes::new(&compiled.graph, &compiled.function_index.declared);
    expr::ExprCompiler {
        graph: &compiled.graph,
        by_node: &compiled.by_node,
        prefixes: &prefixes,
        functions: &compiled.function_index,
    }
    .compile(node)
}

struct Context<'a> {
    graph: &'a Graph,
    by_node: &'a HashMap<Term, ShapeId>,
    node_shape_types: &'a HashSet<Term>,
    property_shape_types: &'a HashSet<Term>,
    class_types: &'a HashSet<Term>,
    prefixes: &'a sparql::Prefixes<'a>,
    components: &'a [sparql::Component],
    functions: &'a FunctionIndex,
}

impl Context<'_> {
    /// The compiler for the node expressions of this graph.
    fn expressions(&self) -> expr::ExprCompiler<'_> {
        expr::ExprCompiler {
            graph: self.graph,
            by_node: self.by_node,
            prefixes: self.prefixes,
            functions: self.functions,
        }
    }

    fn has_type_in(&self, node: &Term, classes: &HashSet<Term>) -> bool {
        self.graph.types(node).iter().any(|t| classes.contains(t))
    }

    /// True if the node is both a node shape and a class.
    fn is_class_shape(&self, node: &Term) -> bool {
        self.has_type_in(node, self.node_shape_types) && self.has_type_in(node, self.class_types)
    }

    /// The shapes that the values of `sh:condition` stand for: each value,
    /// followed by the class shapes it inherits from if it is one itself.
    /// A value that is not a shape is reported through `ill`.
    fn conditions(&self, values: &[Term], ill: &mut dyn FnMut(String)) -> Vec<ShapeId> {
        let mut conditions = Vec::new();
        for value in values {
            let Some(id) = self.by_node.get(value).copied() else {
                ill(format!("sh:condition must be a shape, got {value}"));
                continue;
            };
            conditions.push(id);
            if self.is_class_shape(value) {
                let mut seen = HashSet::from([value.clone()]);
                let mut queue = self.graph.objects(value, rdfs::SUB_CLASS_OF);
                while let Some(class) = queue.pop() {
                    if !seen.insert(class.clone()) {
                        continue;
                    }
                    if self.is_class_shape(&class) {
                        if let Some(id) = self.by_node.get(&class) {
                            conditions.push(*id);
                        }
                    }
                    queue.extend(self.graph.objects(&class, rdfs::SUB_CLASS_OF));
                }
            }
        }
        conditions
    }

    fn shape(&self, node: &Term) -> Shape {
        let mut properties: HashMap<String, Vec<Term>> = HashMap::new();
        for (predicate, object) in self.graph.outgoing(node) {
            properties
                .entry(predicate.into_string())
                .or_default()
                .push(object);
        }
        let mut builder = Builder {
            context: self,
            node,
            properties,
            path: None,
            ill_formed: None,
            unsupported: None,
            constraints: Vec::new(),
        };
        builder.build()
    }
}

/// Settings read from the reifiers of a constraint's triples.
#[derive(Default)]
struct Meta {
    severity: Option<NamedNode>,
    messages: Vec<Literal>,
    deactivated: Option<Expr>,
}

struct Builder<'a> {
    context: &'a Context<'a>,
    node: &'a Term,
    properties: HashMap<String, Vec<Term>>,
    path: Option<Path>,
    ill_formed: Option<String>,
    unsupported: Option<String>,
    constraints: Vec<Constraint>,
}

impl Builder<'_> {
    fn ill(&mut self, message: impl Into<String>) {
        self.ill_formed.get_or_insert_with(|| message.into());
    }

    fn all(&self, predicate: &str) -> Vec<Term> {
        self.properties.get(predicate).cloned().unwrap_or_default()
    }

    /// The single value of a property that allows at most one.
    fn one(&mut self, predicate: &str) -> Option<Term> {
        let mut values = self.all(predicate);
        if values.len() > 1 {
            self.ill(format!("more than one value for {}", local(predicate)));
            return None;
        }
        values.pop()
    }

    fn integer(&mut self, predicate: &str) -> Option<(i128, Term)> {
        let value = self.one(predicate)?;
        match literal::integer_value(&value) {
            Some(n) => Some((n, value)),
            None => {
                self.ill(format!(
                    "{} must be an integer, got {value}",
                    local(predicate)
                ));
                None
            }
        }
    }

    /// The value of a boolean parameter. Only the literal `true` itself
    /// switches a parameter on: `"1"^^xsd:boolean` is a valid boolean, but it
    /// is a different term, and the constraint definitions test for `true`.
    fn boolean(&mut self, predicate: &str) -> Option<(bool, Term)> {
        let value = self.one(predicate)?;
        if literal::boolean_value(&value).is_none() {
            self.ill(format!(
                "{} must be a boolean, got {value}",
                local(predicate)
            ));
            return None;
        }
        Some((literal::is_true(&value), value))
    }

    fn iri(&mut self, predicate: &str, value: &Term) -> Option<NamedNode> {
        match value {
            Term::NamedNode(n) => Some(n.clone()),
            other => {
                self.ill(format!("{} must be an IRI, got {other}", local(predicate)));
                None
            }
        }
    }

    /// An IRI, or the members of a list of IRIs.
    fn iri_or_list(&mut self, predicate: &str, value: &Term) -> Option<Vec<NamedNode>> {
        if let Term::NamedNode(n) = value {
            return Some(vec![n.clone()]);
        }
        let members = self.list(predicate, value)?;
        members.iter().map(|m| self.iri(predicate, m)).collect()
    }

    fn list(&mut self, predicate: &str, value: &Term) -> Option<Vec<Term>> {
        let list = self.context.graph.list(value);
        if list.is_none() {
            self.ill(format!(
                "{} must be a well-formed list, got {value}",
                local(predicate)
            ));
        }
        list
    }

    fn shape_id(&mut self, predicate: &str, value: &Term) -> Option<ShapeId> {
        let id = self.context.by_node.get(value).copied();
        if id.is_none() {
            self.ill(format!("{} must be a shape, got {value}", local(predicate)));
        }
        id
    }

    fn shape_list(&mut self, predicate: &str, value: &Term) -> Option<Vec<ShapeId>> {
        let members = self.list(predicate, value)?;
        members
            .iter()
            .map(|m| self.shape_id(predicate, m))
            .collect()
    }

    fn path_value(&mut self, predicate: &str, value: &Term) -> Option<Path> {
        match Path::parse(self.context.graph, value) {
            Ok(path) => Some(path),
            Err(e) => {
                self.ill(format!("{}: {e}", local(predicate)));
                None
            }
        }
    }

    /// Reads `sh:severity`, `sh:message` and `sh:deactivated` from the
    /// reifiers of the triples that declare a constraint.
    fn meta(&mut self, triples: &[(&str, &Term)]) -> Meta {
        let graph = self.context.graph;
        let mut meta = Meta::default();
        for (predicate, value) in triples {
            for reifier in graph.reifiers(self.node, &named(predicate), value) {
                for severity in graph.objects(&reifier, sh::SEVERITY) {
                    let Some(severity) = self.iri(sh::SEVERITY, &severity) else {
                        continue;
                    };
                    if meta.severity.as_ref().is_some_and(|s| *s != severity) {
                        self.ill(format!(
                            "more than one sh:severity on the reifiers of {}",
                            local(predicate)
                        ));
                    }
                    meta.severity = Some(severity);
                }
                for message in graph.objects(&reifier, sh::MESSAGE) {
                    match message {
                        Term::Literal(l) => meta.messages.push(l),
                        other => self.ill(format!("sh:message must be a literal, got {other}")),
                    }
                }
                for deactivated in graph.objects(&reifier, sh::DEACTIVATED) {
                    if meta.deactivated.is_some() {
                        self.ill(format!(
                            "more than one sh:deactivated on the reifiers of {}",
                            local(predicate)
                        ));
                    }
                    meta.deactivated = self.expression(sh::DEACTIVATED, &deactivated);
                }
            }
        }
        meta
    }

    fn push(&mut self, component: &'static str, kind: ConstraintKind, triples: &[(&str, &Term)]) {
        let meta = self.meta(triples);
        self.constraints.push(Constraint {
            component: named(component),
            kind,
            severity: meta.severity,
            messages: meta.messages,
            deactivated: meta.deactivated,
        });
    }

    fn build(&mut self) -> Shape {
        let context = self.context;
        let node = self.node;

        // Path.
        let paths = self.all(sh::PATH);
        match paths.as_slice() {
            [] => {}
            [path] => self.path = self.path_value(sh::PATH, path),
            _ => self.ill("more than one value for sh:path"),
        }
        let is_property_shape = !paths.is_empty();

        // Targets.
        let declares_targets = TARGET_PREDICATES
            .iter()
            .any(|p| self.properties.contains_key(*p));
        let mut targets = Vec::new();
        for value in self.all(sh::TARGET_NODE) {
            if let Some(expr) = self.expression(sh::TARGET_NODE, &value) {
                targets.push(Target::Node(expr));
            }
        }
        for value in self.all(sh::TARGET_CLASS) {
            if self.iri(sh::TARGET_CLASS, &value).is_some() {
                targets.push(Target::Class(value));
            }
        }
        for value in self.all(sh::TARGET_SUBJECTS_OF) {
            if let Some(p) = self.iri(sh::TARGET_SUBJECTS_OF, &value) {
                targets.push(Target::SubjectsOf(p));
            }
        }
        for value in self.all(sh::TARGET_OBJECTS_OF) {
            if let Some(p) = self.iri(sh::TARGET_OBJECTS_OF, &value) {
                targets.push(Target::ObjectsOf(p));
            }
        }
        for value in self.all(sh::TARGET_WHERE) {
            if let Some(id) = self.shape_id(sh::TARGET_WHERE, &value) {
                targets.push(Target::Where(id));
            }
        }
        let typed_shape = context.has_type_in(node, context.node_shape_types)
            || context.has_type_in(node, context.property_shape_types);
        if typed_shape && context.has_type_in(node, context.class_types) {
            if node.is_named_node() {
                targets.push(Target::Class(node.clone()));
            } else {
                self.ill("a shape that is also a class must be an IRI");
            }
        }

        // Shape-level settings.
        let severity = self
            .one(sh::SEVERITY)
            .and_then(|value| self.iri(sh::SEVERITY, &value));
        let mut messages = Vec::new();
        for value in self.all(sh::MESSAGE) {
            match value {
                Term::Literal(l) => messages.push(l),
                other => self.ill(format!("sh:message must be a literal, got {other}")),
            }
        }
        let deactivated = self
            .one(sh::DEACTIVATED)
            .and_then(|value| self.expression(sh::DEACTIVATED, &value));

        // Conditions, including the class shapes a condition inherits from.
        let mut problems = Vec::new();
        let conditions = context.conditions(&self.all(sh::CONDITION), &mut |message| {
            problems.push(message);
        });
        for problem in problems {
            self.ill(problem);
        }

        // Rules.
        if self.properties.contains_key(sh::RULE) && !node.is_named_node() {
            self.ill("a shape that has rules (sh:rule) must be an IRI");
        }

        // sh:values and sh:defaultValue.
        let value_expr = |builder: &mut Self, predicate: &str| -> Option<Expr> {
            let value = builder.one(predicate)?;
            if !matches!(builder.path, Some(Path::Predicate(_))) {
                builder.ill(format!(
                    "{} needs a property shape whose path is a single predicate",
                    local(predicate)
                ));
                return None;
            }
            builder.expression(predicate, &value)
        };
        let values = value_expr(self, sh::VALUES);
        let default_value = value_expr(self, sh::DEFAULT_VALUE);

        // Features outside Core.
        for (predicate, what) in UNSUPPORTED {
            if self.properties.contains_key(predicate) {
                self.unsupported
                    .get_or_insert_with(|| format!("{what} are not implemented"));
            }
        }

        self.constraints(is_property_shape);
        self.sparql_constraints();
        self.component_constraints(is_property_shape);
        self.expression_constraints();

        let problem = match (self.unsupported.take(), self.ill_formed.take()) {
            (Some(message), _) => Some(Problem::Unsupported(message)),
            (None, Some(message)) => Some(Problem::IllFormed(message)),
            (None, None) => None,
        };
        Shape {
            node: node.clone(),
            path: self.path.take(),
            targets,
            declares_targets,
            deactivated,
            conditions,
            severity,
            messages,
            values,
            default_value,
            constraints: std::mem::take(&mut self.constraints),
            problem,
        }
    }

    fn constraints(&mut self, is_property_shape: bool) {
        use ConstraintKind as K;
        let graph = self.context.graph;
        let property_only = |builder: &mut Self, predicate: &str| {
            if !is_property_shape && builder.properties.contains_key(predicate) {
                builder.ill(format!("node shapes cannot have {}", local(predicate)));
            }
        };

        // Value type.
        for value in self.all(sh::CLASS) {
            if let Some(classes) = self.iri_or_list(sh::CLASS, &value) {
                let classes = classes.into_iter().map(Term::from).collect();
                self.push(sh::CLASS_CC, K::Class(classes), &[(sh::CLASS, &value)]);
            }
        }
        if let Some(value) = self.one(sh::DATATYPE) {
            if let Some(datatypes) = self.iri_or_list(sh::DATATYPE, &value) {
                self.push(
                    sh::DATATYPE_CC,
                    K::Datatype(datatypes),
                    &[(sh::DATATYPE, &value)],
                );
            }
        }
        if let Some(value) = self.one(sh::NODE_KIND) {
            if let Some(kinds) = self.node_kinds(&value) {
                self.push(
                    sh::NODE_KIND_CC,
                    K::NodeKind(kinds),
                    &[(sh::NODE_KIND, &value)],
                );
            }
        }

        // Cardinality.
        property_only(self, sh::MIN_COUNT);
        property_only(self, sh::MAX_COUNT);
        if let Some((n, value)) = self.integer(sh::MIN_COUNT) {
            self.push(sh::MIN_COUNT_CC, K::MinCount(n), &[(sh::MIN_COUNT, &value)]);
        }
        if let Some((n, value)) = self.integer(sh::MAX_COUNT) {
            self.push(sh::MAX_COUNT_CC, K::MaxCount(n), &[(sh::MAX_COUNT, &value)]);
        }

        // Value range.
        let ranges = [
            (
                sh::MIN_EXCLUSIVE,
                sh::MIN_EXCLUSIVE_CC,
                RangeOp::MinExclusive,
            ),
            (
                sh::MIN_INCLUSIVE,
                sh::MIN_INCLUSIVE_CC,
                RangeOp::MinInclusive,
            ),
            (
                sh::MAX_EXCLUSIVE,
                sh::MAX_EXCLUSIVE_CC,
                RangeOp::MaxExclusive,
            ),
            (
                sh::MAX_INCLUSIVE,
                sh::MAX_INCLUSIVE_CC,
                RangeOp::MaxInclusive,
            ),
        ];
        for (predicate, component, op) in ranges {
            if let Some(value) = self.one(predicate) {
                if value.is_literal() {
                    self.push(
                        component,
                        K::Range(op, value.clone()),
                        &[(predicate, &value)],
                    );
                } else {
                    self.ill(format!(
                        "{} must be a literal, got {value}",
                        local(predicate)
                    ));
                }
            }
        }

        // Strings.
        if let Some((n, value)) = self.integer(sh::MIN_LENGTH) {
            self.push(
                sh::MIN_LENGTH_CC,
                K::MinLength(n),
                &[(sh::MIN_LENGTH, &value)],
            );
        }
        if let Some((n, value)) = self.integer(sh::MAX_LENGTH) {
            self.push(
                sh::MAX_LENGTH_CC,
                K::MaxLength(n),
                &[(sh::MAX_LENGTH, &value)],
            );
        }
        let flags = self.one(sh::FLAGS);
        if let Some(pattern) = self.one(sh::PATTERN) {
            match self.regex(&pattern, flags.as_ref()) {
                Ok(regex) => {
                    let mut triples = vec![(sh::PATTERN, &pattern)];
                    if let Some(flags) = &flags {
                        triples.push((sh::FLAGS, flags));
                    }
                    self.push(sh::PATTERN_CC, K::Pattern(regex), &triples);
                }
                Err(e) => self.ill(e),
            }
        }
        if let Some((b, value)) = self.boolean(sh::SINGLE_LINE) {
            self.push(
                sh::SINGLE_LINE_CC,
                K::SingleLine(b),
                &[(sh::SINGLE_LINE, &value)],
            );
        }
        if let Some(value) = self.one(sh::LANGUAGE_IN) {
            if let Some(members) = self.list(sh::LANGUAGE_IN, &value) {
                let mut ranges = Vec::new();
                for member in &members {
                    match member {
                        Term::Literal(l) => ranges.push(l.value().to_owned()),
                        other => self.ill(format!(
                            "sh:languageIn members must be strings, got {other}"
                        )),
                    }
                }
                self.push(
                    sh::LANGUAGE_IN_CC,
                    K::LanguageIn(ranges),
                    &[(sh::LANGUAGE_IN, &value)],
                );
            }
        }
        property_only(self, sh::UNIQUE_LANG);
        if let Some((b, value)) = self.boolean(sh::UNIQUE_LANG) {
            self.push(
                sh::UNIQUE_LANG_CC,
                K::UniqueLang(b),
                &[(sh::UNIQUE_LANG, &value)],
            );
        }

        // Lists.
        for value in self.all(sh::MEMBER_SHAPE) {
            if let Some(id) = self.shape_id(sh::MEMBER_SHAPE, &value) {
                self.push(
                    sh::MEMBER_SHAPE_CC,
                    K::MemberShape(id),
                    &[(sh::MEMBER_SHAPE, &value)],
                );
            }
        }
        if let Some((n, value)) = self.integer(sh::MIN_LIST_LENGTH) {
            if n < 0 {
                self.ill("sh:minListLength must not be negative");
            }
            self.push(
                sh::MIN_LIST_LENGTH_CC,
                K::MinListLength(n),
                &[(sh::MIN_LIST_LENGTH, &value)],
            );
        }
        if let Some((n, value)) = self.integer(sh::MAX_LIST_LENGTH) {
            if n < 0 {
                self.ill("sh:maxListLength must not be negative");
            }
            self.push(
                sh::MAX_LIST_LENGTH_CC,
                K::MaxListLength(n),
                &[(sh::MAX_LIST_LENGTH, &value)],
            );
        }
        if let Some((b, value)) = self.boolean(sh::UNIQUE_MEMBERS) {
            self.push(
                sh::UNIQUE_MEMBERS_CC,
                K::UniqueMembers(b),
                &[(sh::UNIQUE_MEMBERS, &value)],
            );
        }

        // Property pairs.
        property_only(self, sh::LESS_THAN);
        property_only(self, sh::LESS_THAN_OR_EQUALS);
        type PathKind = fn(Path) -> ConstraintKind;
        let pairs: [(&str, &'static str, PathKind); 5] = [
            (sh::EQUALS, sh::EQUALS_CC, K::Equals),
            (sh::DISJOINT, sh::DISJOINT_CC, K::Disjoint),
            (sh::SUBSET_OF, sh::SUBSET_OF_CC, K::SubsetOf),
            (sh::LESS_THAN, sh::LESS_THAN_CC, K::LessThan),
            (
                sh::LESS_THAN_OR_EQUALS,
                sh::LESS_THAN_OR_EQUALS_CC,
                K::LessThanOrEquals,
            ),
        ];
        for (predicate, component, kind) in pairs {
            for value in self.all(predicate) {
                if let Some(path) = self.path_value(predicate, &value) {
                    self.push(component, kind(path), &[(predicate, &value)]);
                }
            }
        }

        // Logical.
        for value in self.all(sh::NOT) {
            if let Some(id) = self.shape_id(sh::NOT, &value) {
                self.push(sh::NOT_CC, K::Not(id), &[(sh::NOT, &value)]);
            }
        }
        type ListKind = fn(Vec<ShapeId>) -> ConstraintKind;
        let logical: [(&str, &'static str, ListKind); 3] = [
            (sh::AND, sh::AND_CC, K::And),
            (sh::OR, sh::OR_CC, K::Or),
            (sh::XONE, sh::XONE_CC, K::Xone),
        ];
        for (predicate, component, kind) in logical {
            for value in self.all(predicate) {
                if let Some(ids) = self.shape_list(predicate, &value) {
                    self.push(component, kind(ids), &[(predicate, &value)]);
                }
            }
        }

        // Shape-based.
        type ShapeKind = fn(ShapeId) -> ConstraintKind;
        let shape_based: [(&str, &'static str, ShapeKind); 3] = [
            (sh::NODE, sh::NODE_CC, K::Node),
            (sh::PROPERTY, sh::PROPERTY_CC, K::Property),
            (sh::SOME_VALUE, sh::SOME_VALUE_CC, K::SomeValue),
        ];
        for (predicate, component, kind) in shape_based {
            for value in self.all(predicate) {
                if let Some(id) = self.shape_id(predicate, &value) {
                    self.push(component, kind(id), &[(predicate, &value)]);
                }
            }
        }

        // Qualified value shapes.
        property_only(self, sh::QUALIFIED_VALUE_SHAPE);
        let min = self.integer(sh::QUALIFIED_MIN_COUNT);
        let max = self.integer(sh::QUALIFIED_MAX_COUNT);
        let disjoint = self.boolean(sh::QUALIFIED_VALUE_SHAPES_DISJOINT);
        if let Some(value) = self.one(sh::QUALIFIED_VALUE_SHAPE) {
            if let Some(shape) = self.shape_id(sh::QUALIFIED_VALUE_SHAPE, &value) {
                let mut siblings = Vec::new();
                if matches!(disjoint, Some((true, _))) {
                    for parent in graph.subjects(sh::PROPERTY, self.node) {
                        for sibling in graph.objects(&parent, sh::PROPERTY) {
                            for other in graph.objects(&sibling, sh::QUALIFIED_VALUE_SHAPE) {
                                if other == value {
                                    continue;
                                }
                                if let Some(id) = self.context.by_node.get(&other) {
                                    if !siblings.contains(id) {
                                        siblings.push(*id);
                                    }
                                }
                            }
                        }
                    }
                }
                let mut triples = vec![(sh::QUALIFIED_VALUE_SHAPE, &value)];
                if let Some((_, d)) = &disjoint {
                    triples.push((sh::QUALIFIED_VALUE_SHAPES_DISJOINT, d));
                }
                if let Some((count, literal)) = &min {
                    let mut triples = triples.clone();
                    triples.push((sh::QUALIFIED_MIN_COUNT, literal));
                    let kind = K::QualifiedMin {
                        shape,
                        count: *count,
                        siblings: siblings.clone(),
                    };
                    self.push(sh::QUALIFIED_MIN_COUNT_CC, kind, &triples);
                }
                if let Some((count, literal)) = &max {
                    triples.push((sh::QUALIFIED_MAX_COUNT, literal));
                    let kind = K::QualifiedMax {
                        shape,
                        count: *count,
                        siblings,
                    };
                    self.push(sh::QUALIFIED_MAX_COUNT_CC, kind, &triples);
                }
            }
        }

        // Reifier shapes.
        let required = self.boolean(sh::REIFICATION_REQUIRED);
        for value in self.all(sh::REIFIER_SHAPE) {
            if !matches!(self.path, Some(Path::Predicate(_))) {
                self.ill("sh:reifierShape needs a property shape whose path is a single predicate");
                continue;
            }
            if let Some(shape) = self.shape_id(sh::REIFIER_SHAPE, &value) {
                let mut triples = vec![(sh::REIFIER_SHAPE, &value)];
                if let Some((_, r)) = &required {
                    triples.push((sh::REIFICATION_REQUIRED, r));
                }
                let kind = K::Reifier {
                    shape,
                    required: matches!(required, Some((true, _))),
                };
                self.push(sh::REIFIER_SHAPE_CC, kind, &triples);
            }
        }

        // Closed shapes.
        let ignored_list = self.one(sh::IGNORED_PROPERTIES);
        if let Some(closed) = self.one(sh::CLOSED) {
            let by_types = is_iri(&closed, sh::BY_TYPES);
            let active = by_types || literal::is_true(&closed);
            if !by_types && literal::boolean_value(&closed).is_none() {
                self.ill(format!(
                    "sh:closed must be a boolean or sh:ByTypes, got {closed}"
                ));
            }
            let mut ignored = HashSet::new();
            if let Some(list) = &ignored_list {
                for member in self.list(sh::IGNORED_PROPERTIES, list).unwrap_or_default() {
                    ignored.extend(self.iri(sh::IGNORED_PROPERTIES, &member));
                }
            }
            if active {
                let mut allowed = HashSet::new();
                for property_shape in self.all(sh::PROPERTY) {
                    for path in graph.objects(&property_shape, sh::PATH) {
                        if let Term::NamedNode(p) = path {
                            allowed.insert(p);
                        }
                    }
                }
                let mut triples = vec![(sh::CLOSED, &closed)];
                if let Some(list) = &ignored_list {
                    triples.push((sh::IGNORED_PROPERTIES, list));
                }
                let kind = K::Closed {
                    by_types,
                    allowed,
                    ignored,
                };
                self.push(sh::CLOSED_CC, kind, &triples);
            }
        }

        // Others.
        for value in self.all(sh::HAS_VALUE) {
            self.push(
                sh::HAS_VALUE_CC,
                K::HasValue(value.clone()),
                &[(sh::HAS_VALUE, &value)],
            );
        }
        if let Some(value) = self.one(sh::IN) {
            if let Some(members) = self.list(sh::IN, &value) {
                self.push(sh::IN_CC, K::In(members), &[(sh::IN, &value)]);
            }
        }
        for value in self.all(sh::ROOT_CLASS) {
            if let Some(classes) = self.iri_or_list(sh::ROOT_CLASS, &value) {
                let classes = classes.into_iter().map(Term::from).collect();
                self.push(
                    sh::ROOT_CLASS_CC,
                    K::RootClass(classes),
                    &[(sh::ROOT_CLASS, &value)],
                );
            }
        }
        for value in self.all(sh::UNIQUE_VALUES_FOR) {
            if let Some(properties) = self.iri_or_list(sh::UNIQUE_VALUES_FOR, &value) {
                self.push(
                    sh::UNIQUE_VALUES_FOR_CC,
                    K::UniqueValuesFor(properties),
                    &[(sh::UNIQUE_VALUES_FOR, &value)],
                );
            }
        }
    }

    fn node_kinds(&mut self, value: &Term) -> Option<NodeKinds> {
        let single = |iri: &str| -> Option<u8> {
            Some(match iri {
                sh::IRI => NodeKinds::IRI,
                sh::BLANK_NODE => NodeKinds::BLANK_NODE,
                sh::LITERAL => NodeKinds::LITERAL,
                sh::TRIPLE_TERM => NodeKinds::TRIPLE_TERM,
                _ => return None,
            })
        };
        let combined = |iri: &str| -> Option<u8> {
            Some(match iri {
                sh::BLANK_NODE_OR_IRI => NodeKinds::BLANK_NODE | NodeKinds::IRI,
                sh::BLANK_NODE_OR_LITERAL => NodeKinds::BLANK_NODE | NodeKinds::LITERAL,
                sh::IRI_OR_LITERAL => NodeKinds::IRI | NodeKinds::LITERAL,
                other => return single(other),
            })
        };
        let mask = match value {
            Term::NamedNode(n) => combined(n.as_str()),
            _ => {
                let members = self.list(sh::NODE_KIND, value)?;
                members.iter().try_fold(0u8, |mask, member| match member {
                    Term::NamedNode(n) => single(n.as_str()).map(|bit| mask | bit),
                    _ => None,
                })
            }
        };
        if mask.is_none() {
            self.ill(format!("{value} is not a valid sh:nodeKind"));
        }
        mask.map(NodeKinds)
    }

    /// Builds the regular expression of `sh:pattern`, with SPARQL REGEX flags.
    fn regex(&self, pattern: &Term, flags: Option<&Term>) -> Result<regex::Regex, String> {
        let Term::Literal(pattern) = pattern else {
            return Err(format!("sh:pattern must be a string, got {pattern}"));
        };
        let flags = match flags {
            None => "",
            Some(Term::Literal(l)) => l.value(),
            Some(other) => return Err(format!("sh:flags must be a string, got {other}")),
        };
        let source = if flags.contains('q') {
            regex::escape(pattern.value())
        } else {
            pattern.value().to_owned()
        };
        let mut builder = RegexBuilder::new(&source);
        for flag in flags.chars() {
            match flag {
                'i' => builder.case_insensitive(true),
                's' => builder.dot_matches_new_line(true),
                'm' => builder.multi_line(true),
                'x' => builder.ignore_whitespace(true),
                'q' => &mut builder,
                other => return Err(format!("unknown sh:flags character '{other}'")),
            };
        }
        builder
            .build()
            .map_err(|e| format!("sh:pattern {pattern} is not a valid regular expression: {e}"))
    }
}
