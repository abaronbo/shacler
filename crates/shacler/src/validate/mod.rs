//! The validation run: targets, conformance checking and constraint dispatch.

mod components;
mod expr;
mod rules;
mod sparql;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use crate::Options;
use crate::error::{Failure, FailureKind};
use crate::ir::{Compiled, Constraint, Expr, Problem, Shape, ShapeId, Target};
use crate::literal;
use crate::message::default_message;
use crate::path::Path;
use crate::rdf::{Graph, Literal, NamedNode, Term, TermSet, Triple, named};
use crate::report::{ValidationReport, ValidationResult};
use crate::sparql::{Engine, RuleScope};

use crate::vocab::{rdf, rdfs, sh};
use expr::Scope;
pub(crate) use expr::evaluate;
pub(crate) use rules::infer;

/// Result type inside a run.
pub(crate) type Check<T = ()> = Result<T, Failure>;

/// Where validation results go.
pub(crate) enum Sink<'r> {
    /// Building a report: keep every result.
    Collect(&'r mut Vec<ValidationResult>),
    /// Checking conformance: only remember whether a result with a
    /// disallowed severity was produced, and stop as soon as one was.
    Probe { violated: bool },
}

impl Sink<'_> {
    /// True if results are being kept, not just tested for.
    fn collecting(&self) -> bool {
        matches!(self, Sink::Collect(_))
    }

    /// True if nothing more needs to be computed for this sink.
    fn done(&self) -> bool {
        matches!(self, Sink::Probe { violated: true })
    }
}

/// The parts of a validation result that the validator decides.
#[derive(Default)]
pub(super) struct Finding<'x> {
    /// `sh:value`
    pub value: Option<&'x Term>,
    /// The result path, where it is not the shape's own path.
    pub path: Option<Path>,
    pub details: Vec<ValidationResult>,
    /// Messages that take the place of the declared ones.
    pub messages: Option<Vec<Literal>>,
    /// `sh:sourceConstraint`: the `sh:sparql` constraint or `sh:expression`
    /// that produced the result, or the shape `sh:nodeByExpression` found.
    pub source_constraint: Option<&'x Term>,
    /// The triples that describe the source constraint if it is a blank
    /// node.
    pub source_constraint_copy: &'x [Triple],
}

/// A conformance check that is currently being computed.
struct Frame {
    /// True if this check was entered through an edge under which assuming
    /// conformance would be unsound: negation, counting, a condition or a
    /// where-target.
    negative: bool,
}

/// State of one validation run. Nothing here outlives the run, and nothing is
/// global, so runs are independent of each other.
pub(crate) struct Run<'a> {
    shapes: &'a Compiled,
    /// The same shapes, as functions that are called from queries keep
    /// them.
    shared: &'a Arc<Compiled>,
    data: &'a Graph,
    options: &'a Options,
    /// Severities that make a node non-conforming.
    disallowed: Vec<NamedNode>,
    /// Conformance checks in progress, innermost last.
    stack: Vec<Frame>,
    in_progress: HashMap<(ShapeId, Term), usize>,
    /// Finished conformance checks.
    memo: HashMap<(ShapeId, Term), bool>,
    /// Lowest stack index whose unfinished result the current check relied on.
    lowest_assumed: usize,
    depth: usize,
    targets: HashMap<ShapeId, Rc<TermSet>>,
    targets_in_progress: HashSet<ShapeId>,
    /// Nodes that declare their shape with `sh:shape` in the data graph.
    explicit_targets: HashMap<ShapeId, Vec<Term>>,
    superclasses: HashMap<Term, Rc<HashSet<Term>>>,
    /// How many levels of `sh:detail` are being collected right now.
    detail_level: usize,
    /// The (shape, node) pairs whose details are being collected.
    detail_active: HashSet<(ShapeId, Term)>,
    unique_values: HashMap<(ShapeId, usize), Rc<components::UniqueIndex>>,
    /// The query engine, built when the first query runs.
    engine: Option<Rc<Engine>>,
    /// How many queries deep this run is: a function that a query calls
    /// evaluates its body in a run of its own.
    function_depth: usize,
    /// A failure inside a function that a query called. The query only sees
    /// an error; the failure waits here for the run that started the query.
    pending: Arc<Mutex<Option<Failure>>>,
    /// What queries see besides the data graph while rules are executed.
    scope: RuleScope,
}

/// The data graph together with the triples that the rules of the shapes
/// graph infer from it, if the shapes graph asks for that with
/// `sh:entailment`.
fn entailed(
    data: &Graph,
    shapes: &Arc<Compiled>,
    options: &Options,
) -> Result<Option<Graph>, Failure> {
    match rules::entailment(shapes)? {
        Some(rule_sets) => Ok(Some(infer(data, shapes, options, &rule_sets)?.evaluation)),
        None => Ok(None),
    }
}

/// Validates `data` against `shapes`.
///
/// If the shapes graph asks for the entailment of its rules with
/// `sh:entailment`, the rules are executed first and the data graph together
/// with the inferred triples is what gets validated.
pub(crate) fn validate(
    data: &Graph,
    shapes: &Arc<Compiled>,
    options: &Options,
) -> Result<ValidationReport, Failure> {
    let entailed = entailed(data, shapes, options)?;
    let data = entailed.as_ref().unwrap_or(data);
    let mut run = Run::new(data, shapes, options);
    let mut results = Vec::new();
    for id in 0..shapes.shapes.len() {
        let targets = run.targets(id)?;
        for focus in targets.iter() {
            run.validate_shape(id, focus, &mut Sink::Collect(&mut results))?;
        }
    }
    Ok(ValidationReport::new(
        results,
        &run.disallowed,
        options.conformance_disallows.clone(),
    ))
}

/// Validates one node against one shape, ignoring the shape's targets.
pub(crate) fn validate_node(
    data: &Graph,
    shapes: &Arc<Compiled>,
    options: &Options,
    focus: &Term,
    shape: &Term,
) -> Result<ValidationReport, Failure> {
    let id = *shapes.by_node.get(shape).ok_or_else(|| {
        Failure::new(
            FailureKind::IllFormedShapesGraph,
            format!("{shape} is not a shape in the shapes graph"),
        )
    })?;
    let entailed = entailed(data, shapes, options)?;
    let data = entailed.as_ref().unwrap_or(data);
    let mut run = Run::new(data, shapes, options);
    let mut results = Vec::new();
    run.validate_shape(id, focus, &mut Sink::Collect(&mut results))?;
    Ok(ValidationReport::new(
        results,
        &run.disallowed,
        options.conformance_disallows.clone(),
    ))
}

fn fail(kind: FailureKind, message: impl Into<String>) -> Failure {
    Failure::new(kind, message)
}

fn problem_failure(problem: &Problem) -> Failure {
    match problem {
        Problem::IllFormed(message) => fail(FailureKind::IllFormedShapesGraph, message.clone()),
        Problem::Unsupported(message) => fail(FailureKind::Unsupported, message.clone()),
    }
}

impl<'a> Run<'a> {
    fn new(data: &'a Graph, shapes: &'a Arc<Compiled>, options: &'a Options) -> Self {
        let disallowed = options
            .conformance_disallows
            .clone()
            .unwrap_or_else(|| vec![named(sh::VIOLATION), named(sh::WARNING), named(sh::INFO)]);
        let mut explicit_targets: HashMap<ShapeId, Vec<Term>> = HashMap::new();
        for (node, shape) in data.with_predicate(sh::SHAPE) {
            if let Some(id) = shapes.by_node.get(&shape) {
                explicit_targets.entry(*id).or_default().push(node);
            }
        }
        Self {
            shapes,
            shared: shapes,
            data,
            options,
            disallowed,
            stack: Vec::new(),
            in_progress: HashMap::new(),
            memo: HashMap::new(),
            lowest_assumed: usize::MAX,
            depth: 0,
            targets: HashMap::new(),
            targets_in_progress: HashSet::new(),
            explicit_targets,
            superclasses: HashMap::new(),
            detail_level: 0,
            detail_active: HashSet::new(),
            unique_values: HashMap::new(),
            engine: None,
            function_depth: 0,
            pending: Arc::new(Mutex::new(None)),
            scope: RuleScope::default(),
        }
    }

    /// The target nodes of a shape.
    fn targets(&mut self, id: ShapeId) -> Check<Rc<TermSet>> {
        if let Some(cached) = self.targets.get(&id) {
            return Ok(cached.clone());
        }
        let shapes = self.shapes;
        let shape = &shapes.shapes[id];
        if !self.targets_in_progress.insert(id) {
            return Err(fail(
                FailureKind::UnsupportedRecursion,
                "the targets of this shape depend on themselves",
            )
            .located(&shape.node, None));
        }
        // A shape that states targets but cannot be used must not be skipped
        // silently, even if the broken part is the target declaration itself.
        if shape.declares_targets {
            if let Some(problem) = &shape.problem {
                self.targets_in_progress.remove(&id);
                return Err(problem_failure(problem).located(&shape.node, None));
            }
        }
        let mut nodes = TermSet::new();
        let result = self.collect_targets(shape, &mut nodes);
        self.targets_in_progress.remove(&id);
        result.map_err(|f| f.located(&shape.node, None))?;
        if let Some(explicit) = self.explicit_targets.get(&id) {
            nodes.extend(explicit.iter().cloned());
        }
        let nodes = Rc::new(nodes);
        self.targets.insert(id, nodes.clone());
        Ok(nodes)
    }

    fn collect_targets(&mut self, shape: &Shape, nodes: &mut TermSet) -> Check {
        for target in &shape.targets {
            match target {
                Target::Node(expr) => nodes.extend(self.eval(expr, None, Scope::Empty)?),
                Target::Class(class) => nodes.extend(self.instances_of(class)),
                Target::SubjectsOf(p) => nodes.extend(
                    self.data
                        .with_predicate(p.as_str())
                        .into_iter()
                        .map(|(s, _)| s),
                ),
                Target::ObjectsOf(p) => nodes.extend(
                    self.data
                        .with_predicate(p.as_str())
                        .into_iter()
                        .map(|(_, o)| o),
                ),
                Target::Where(filter) => {
                    for node in self.data.nodes() {
                        if self.conforms(*filter, &node, true)? {
                            nodes.insert(node);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Evaluates an expression that must produce exactly `true` or `false`.
    fn eval_flag(&mut self, expr: &Expr, focus: &Term) -> Check<bool> {
        let output = self.eval(expr, Some(focus), Scope::Empty)?;
        match output.as_slice() {
            [single] if literal::is_true(single) => Ok(true),
            [single] if literal::is_false(single) => Ok(false),
            _ => Err(fail(
                FailureKind::NodeExpression,
                "sh:deactivated must evaluate to exactly one of true or false",
            )),
        }
    }

    /// The class itself and all its superclasses.
    fn superclasses(&mut self, class: &Term) -> Rc<HashSet<Term>> {
        if let Some(cached) = self.superclasses.get(class) {
            return cached.clone();
        }
        let mut found = HashSet::new();
        let mut queue = vec![class.clone()];
        while let Some(current) = queue.pop() {
            if found.insert(current.clone()) {
                queue.extend(self.data.objects(&current, rdfs::SUB_CLASS_OF));
                if self.options.subclass_of_in_shapes_graph {
                    queue.extend(self.shapes.graph.objects(&current, rdfs::SUB_CLASS_OF));
                }
            }
        }
        let found = Rc::new(found);
        self.superclasses.insert(class.clone(), found.clone());
        found
    }

    /// True if `node` is a SHACL instance of `class` in the data graph.
    fn is_instance_of(&mut self, node: &Term, class: &Term) -> bool {
        self.data
            .types(node)
            .iter()
            .any(|t| self.superclasses(t).contains(class))
    }

    /// All SHACL instances of `class` in the data graph.
    fn instances_of(&mut self, class: &Term) -> TermSet {
        let mut classes = TermSet::new();
        let mut queue = vec![class.clone()];
        while let Some(current) = queue.pop() {
            if classes.insert(current.clone()) {
                queue.extend(self.data.subjects(rdfs::SUB_CLASS_OF, &current));
                if self.options.subclass_of_in_shapes_graph {
                    queue.extend(self.shapes.graph.subjects(rdfs::SUB_CLASS_OF, &current));
                }
            }
        }
        let mut instances = TermSet::new();
        for class in &classes {
            instances.extend(self.data.subjects(rdf::TYPE, class));
        }
        instances
    }

    /// Does `focus` conform to the shape?
    ///
    /// `negative` says whether the caller would be unsound if a recursive
    /// check were answered with "assume it conforms".
    fn conforms(&mut self, id: ShapeId, focus: &Term, negative: bool) -> Check<bool> {
        let key = (id, focus.clone());
        if let Some(&known) = self.memo.get(&key) {
            return Ok(known);
        }
        if let Some(&index) = self.in_progress.get(&key) {
            // The same check is already running further up: the shapes are
            // recursive and the data loops back. SHACL leaves this undefined.
            // On a purely positive cycle, assuming conformance gives the
            // usual greatest-fixpoint reading; anywhere else it would be a
            // guess, so that is a failure.
            let through_negation = negative || self.stack[index + 1..].iter().any(|f| f.negative);
            if through_negation {
                return Err(fail(
                        FailureKind::UnsupportedRecursion,
                        "recursive shapes loop back to the same node through negation, counting, a condition or sh:targetWhere",
                )
                .located(&self.shapes.shapes[id].node, Some(focus)));
            }
            self.lowest_assumed = self.lowest_assumed.min(index);
            return Ok(true);
        }

        let index = self.stack.len();
        self.stack.push(Frame { negative });
        self.in_progress.insert(key.clone(), index);
        let outer_assumed = std::mem::replace(&mut self.lowest_assumed, usize::MAX);

        let mut sink = Sink::Probe { violated: false };
        let result = self.validate_shape(id, focus, &mut sink);

        self.stack.pop();
        self.in_progress.remove(&key);
        // Assumptions about this very check are settled now; assumptions about
        // checks further out still taint the result.
        let assumed = std::mem::replace(&mut self.lowest_assumed, outer_assumed);
        let tainted = assumed < index;
        if tainted {
            self.lowest_assumed = self.lowest_assumed.min(assumed);
        }
        result?;
        let conforms = !sink.done();
        if !tainted {
            self.memo.insert(key, conforms);
        }
        Ok(conforms)
    }

    /// Validates `focus` against the shape, sending results to `sink`.
    fn validate_shape(&mut self, id: ShapeId, focus: &Term, sink: &mut Sink<'_>) -> Check {
        let shapes = self.shapes;
        let shape = &shapes.shapes[id];
        if self.depth >= self.options.max_depth {
            return Err(fail(
                FailureKind::ResourceLimit,
                format!(
                    "shapes are nested more than {} levels deep",
                    self.options.max_depth
                ),
            )
            .located(&shape.node, Some(focus)));
        }
        self.depth += 1;
        let result = self.validate_shape_inner(id, shape, focus, sink);
        self.depth -= 1;
        result.map_err(|f| f.located(&shape.node, Some(focus)))
    }

    fn validate_shape_inner(
        &mut self,
        id: ShapeId,
        shape: &'a Shape,
        focus: &Term,
        sink: &mut Sink<'_>,
    ) -> Check {
        if let Some(problem) = &shape.problem {
            return Err(problem_failure(problem));
        }
        if let Some(expr) = &shape.deactivated {
            if self.eval_flag(expr, focus)? {
                return Ok(());
            }
        }
        for &condition in &shape.conditions {
            if !self.conforms(condition, focus, true)? {
                return Ok(());
            }
        }
        let values = self.value_nodes(shape, focus)?;
        for (index, constraint) in shape.constraints.iter().enumerate() {
            if sink.done() {
                break;
            }
            if let Some(expr) = &constraint.deactivated {
                if self.eval_flag(expr, focus)? {
                    continue;
                }
            }
            let context = components::Context {
                shape_id: id,
                shape,
                constraint,
                index,
                focus,
                values: &values,
            };
            self.execute(&context, sink)?;
        }
        Ok(())
    }

    /// The value nodes of a shape for a focus node.
    fn value_nodes(&mut self, shape: &Shape, focus: &Term) -> Check<TermSet> {
        let Some(path) = &shape.path else {
            return Ok(TermSet::from_iter([focus.clone()]));
        };
        let mut values = path.eval(self.data, focus);
        if let Some(expr) = &shape.values {
            values.extend(self.eval(expr, Some(focus), Scope::Empty)?);
        }
        if values.is_empty() {
            if let Some(expr) = &shape.default_value {
                values.extend(self.eval(expr, Some(focus), Scope::Empty)?);
            }
        }
        Ok(values)
    }

    /// The results that explain why `node` does not conform to a shape, for
    /// `sh:detail`.
    ///
    /// Details are an explanation, not part of the verdict: they are only
    /// collected when a report is being built, they stop at
    /// `Options::detail_depth` levels and at a (shape, node) pair that is
    /// already being explained, and a failure while collecting them just
    /// leaves them out.
    fn details(&mut self, sink: &Sink<'_>, shape: ShapeId, node: &Term) -> Vec<ValidationResult> {
        if !sink.collecting() || self.detail_level >= self.options.detail_depth {
            return Vec::new();
        }
        let key = (shape, node.clone());
        if !self.detail_active.insert(key.clone()) {
            return Vec::new();
        }
        self.detail_level += 1;
        let mut details = Vec::new();
        let outcome = self.validate_shape(shape, node, &mut Sink::Collect(&mut details));
        self.detail_level -= 1;
        self.detail_active.remove(&key);
        match outcome {
            Ok(()) => details,
            Err(_) => Vec::new(),
        }
    }

    /// Reports a validation result for a constraint.
    #[allow(clippy::too_many_arguments)]
    fn emit(
        &self,
        sink: &mut Sink<'_>,
        shape: &Shape,
        constraint: &Constraint,
        focus: &Term,
        value: Option<&Term>,
        path: Option<Path>,
        details: Vec<ValidationResult>,
    ) {
        let finding = Finding {
            value,
            path,
            details,
            ..Finding::default()
        };
        self.emit_finding(sink, shape, constraint, focus, finding);
    }

    /// Reports a validation result for a constraint.
    fn emit_finding(
        &self,
        sink: &mut Sink<'_>,
        shape: &Shape,
        constraint: &Constraint,
        focus: &Term,
        finding: Finding<'_>,
    ) {
        let severity = constraint
            .severity
            .as_ref()
            .or(shape.severity.as_ref())
            .cloned()
            .unwrap_or_else(|| named(sh::VIOLATION));
        match sink {
            Sink::Probe { violated } => {
                if self.disallowed.contains(&severity) {
                    *violated = true;
                }
            }
            Sink::Collect(results) => {
                // Declared messages win: the constraint's own, then the
                // shape's. Only without either is one generated.
                let mut messages = match finding.messages {
                    Some(messages) => messages,
                    None if constraint.messages.is_empty() => shape.messages.clone(),
                    None => constraint.messages.clone(),
                };
                let generated_message = messages.is_empty() && self.options.default_messages;
                if generated_message {
                    messages.push(Literal::new_simple_literal(default_message(
                        self.shapes,
                        constraint,
                        finding.path.as_ref(),
                        finding.source_constraint,
                    )));
                }
                results.push(ValidationResult {
                    focus_node: focus.clone(),
                    severity,
                    source_constraint_component: constraint.component.clone(),
                    source_constraint: finding.source_constraint.cloned(),
                    source_constraint_triples: finding.source_constraint_copy.to_vec(),
                    source_shape: shape.node.clone(),
                    result_path: finding.path.or_else(|| shape.path.clone()),
                    value: finding.value.cloned(),
                    messages,
                    generated_message,
                    details: finding.details,
                });
            }
        }
    }
}
