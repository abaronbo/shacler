//! Evaluating node expressions, and the two constraint components that are
//! defined by one: `sh:expression` and `sh:nodeByExpression`.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use super::components::Context;
use super::{Check, Finding, Run, Sink, fail, problem_failure};
use crate::error::{Failure, FailureKind};
use crate::ir::{ArgKey, Compiled, ConstraintKind, Expr, FunctionId, ShapeId};
use crate::literal;
use crate::path::Path;
use crate::rdf::{Graph, Literal, NamedNode, Term, TermSet, named};
use crate::sparql::{Aggregate, CustomFunction, Engine, SparqlFunction};
use crate::vocab::xsd;

/// How deeply functions declared in the shapes graph may call each other
/// through SPARQL queries. Each level runs a query inside a query.
const MAX_FUNCTION_NESTING: usize = 8;

/// The variables an expression can read besides the focus node.
#[derive(Clone, Copy)]
pub(crate) enum Scope<'s> {
    /// No variables.
    Empty,
    /// Named variables, for `shnex:var`.
    Vars(&'s [(&'s str, &'s Term)]),
    /// The arguments of a custom list parameter function, for
    /// `shnex:arg <index>`. An optional argument may have no value.
    List(&'s [Option<Term>]),
    /// The arguments of a custom named parameter function, for
    /// `shnex:arg <parameter>`: the expressions the call gives.
    Named(&'s [(NamedNode, Expr)]),
}

/// What an argument of a list parameter function evaluated to.
enum Argument {
    Value(Term),
    /// The argument has no output nodes.
    Unbound,
    /// The argument failed, or has more than one output node.
    Failed(Failure),
}

fn failure(message: impl Into<String>) -> Failure {
    fail(FailureKind::NodeExpression, message)
}

fn query_failure(error: String) -> Failure {
    fail(
        FailureKind::Sparql,
        format!("the query could not be evaluated: {error}"),
    )
}

/// True for a failure of the evaluation itself, which a function such as
/// `sparql:coalesce` treats as an error of one argument. Everything else,
/// such as a feature that is not implemented, always ends the evaluation.
fn is_evaluation_failure(failure: &Failure) -> bool {
    matches!(
        failure.kind(),
        FailureKind::NodeExpression | FailureKind::Sparql
    )
}

fn boolean(value: bool) -> Term {
    Literal::new_typed_literal(if value { "true" } else { "false" }, named(xsd::BOOLEAN)).into()
}

fn integer(value: usize) -> Term {
    Literal::new_typed_literal(value.to_string(), named(xsd::INTEGER)).into()
}

/// The nodes without their repetitions, each at its first position.
fn distinct(nodes: Vec<Term>) -> Vec<Term> {
    let mut seen = HashSet::new();
    nodes
        .into_iter()
        .filter(|node| seen.insert(node.clone()))
        .collect()
}

/// A set of nodes as a list in a stable order: the graph index has none.
fn ordered(nodes: TermSet) -> Vec<Term> {
    let mut nodes: Vec<Term> = nodes.into_iter().collect();
    if nodes.len() > 1 {
        nodes.sort_by_cached_key(|node| (node.is_blank_node(), node.to_string()));
    }
    nodes
}

/// The values of the arguments of a function that needs them all: the first
/// failure if there is one, otherwise `None` if an argument has no value.
fn all_values(arguments: Vec<Argument>) -> Check<Option<Vec<Term>>> {
    let mut values = Vec::with_capacity(arguments.len());
    let mut unbound = false;
    for argument in arguments {
        match argument {
            Argument::Value(term) => values.push(term),
            Argument::Unbound => unbound = true,
            Argument::Failed(failure) => return Err(failure),
        }
    }
    Ok((!unbound).then_some(values))
}

/// Evaluates one node expression outside of validation.
pub(crate) fn evaluate(
    data: &Graph,
    shapes: &Arc<Compiled>,
    options: &crate::Options,
    expr: &Expr,
    focus: Option<&Term>,
    scope: &[(String, Term)],
) -> Result<Vec<Term>, Failure> {
    let variables: Vec<(&str, &Term)> = scope
        .iter()
        .map(|(name, term)| (name.as_str(), term))
        .collect();
    let mut run = Run::new(data, shapes, options);
    run.eval(expr, focus, Scope::Vars(&variables))
}

impl<'a> Run<'a> {
    /// Evaluates a node expression for a focus node and a scope.
    pub(super) fn eval(
        &mut self,
        expr: &Expr,
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Term>> {
        match expr {
            Expr::Constant(term) => return Ok(vec![term.clone()]),
            Expr::Empty => return Ok(Vec::new()),
            Expr::List(members) => return Ok(members.clone()),
            _ => {}
        }
        // Expressions nest through functions that call each other and
        // through derived values, and they share the stack with the shapes
        // they are used in.
        if self.depth >= self.options.max_depth {
            return Err(fail(
                FailureKind::ResourceLimit,
                format!(
                    "shapes and node expressions are nested more than {} levels deep",
                    self.options.max_depth
                ),
            ));
        }
        self.depth += 1;
        let result = self.eval_function(expr, focus, scope);
        self.depth -= 1;
        result
    }

    /// One function of the library. Each arm is a call, so that this frame,
    /// which is on the stack once per level of nesting, stays small.
    #[inline(never)]
    fn eval_function(
        &mut self,
        expr: &Expr,
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Term>> {
        match expr {
            Expr::Constant(term) => Ok(vec![term.clone()]),
            Expr::Empty => Ok(Vec::new()),
            Expr::List(members) => Ok(members.clone()),
            Expr::Var(name) => Self::var(name, focus, scope),
            Expr::Arg(key) => self.arg(key, focus, scope),
            Expr::PathValues { path, focus: from } => {
                self.path_values_from(path, from.as_deref(), focus, scope)
            }
            Expr::Exists(inner) => {
                let found = !self.eval(inner, focus, scope)?.is_empty();
                Ok(vec![boolean(found)])
            }
            Expr::If {
                condition,
                then,
                otherwise,
            } => {
                let output = self.eval(condition, focus, scope)?;
                // Only the list ( true ) selects the first branch.
                let branch = match output.as_slice() {
                    [only] if literal::is_true(only) => then,
                    _ => otherwise,
                };
                match branch {
                    Some(branch) => self.eval(branch, focus, scope),
                    None => Ok(Vec::new()),
                }
            }
            Expr::Distinct(inner) => Ok(distinct(self.eval(inner, focus, scope)?)),
            Expr::Intersection(members) => self.intersection(members, focus, scope),
            Expr::Concat(members) => {
                let mut output = Vec::new();
                for member in members {
                    output.extend(self.eval(member, focus, scope)?);
                }
                Ok(output)
            }
            Expr::Remove { nodes, remove } => {
                let removed: HashSet<Term> = self.eval(remove, focus, scope)?.into_iter().collect();
                let mut output = self.eval(nodes, focus, scope)?;
                output.retain(|node| !removed.contains(node));
                Ok(output)
            }
            Expr::FilterShape { nodes, shape } => {
                let input = self.eval(nodes, focus, scope)?;
                self.conforming(input, *shape, usize::MAX)
            }
            Expr::Limit { nodes, limit } => {
                let mut output = self.eval(nodes, focus, scope)?;
                output.truncate(*limit);
                Ok(output)
            }
            Expr::Offset { nodes, offset } => {
                let output = self.eval(nodes, focus, scope)?;
                Ok(output.into_iter().skip(*offset).collect())
            }
            Expr::OrderBy {
                nodes,
                key,
                descending,
            } => self.order_by(nodes, key, *descending, focus, scope),
            Expr::FlatMap { nodes, map } => {
                let input = self.input(nodes.as_deref(), focus, scope)?;
                let mut output = Vec::new();
                for node in &input {
                    output.extend(self.eval(map, Some(node), scope)?);
                }
                Ok(output)
            }
            Expr::FindFirst { nodes, shape } => {
                let input = self.input(nodes.as_deref(), focus, scope)?;
                self.conforming(input, *shape, 1)
            }
            Expr::MatchAll { nodes, shape } => {
                let input = self.input(nodes.as_deref(), focus, scope)?;
                let mut all = true;
                // Every node is checked: a failure has to surface.
                for node in &input {
                    all &= self.conforms(*shape, node, true)?;
                }
                Ok(vec![boolean(all)])
            }
            Expr::Count(inner) => Ok(vec![integer(self.eval(inner, focus, scope)?.len())]),
            Expr::Aggregate(aggregate, inner) => self.aggregate(*aggregate, inner, focus, scope),
            Expr::InstancesOf(classes) => self.instances_of_classes(classes, focus, scope),
            Expr::NodesMatching(shape) => {
                let mut nodes = TermSet::new();
                for node in self.data.nodes() {
                    if self.conforms(*shape, &node, true)? {
                        nodes.insert(node);
                    }
                }
                Ok(ordered(nodes))
            }
            Expr::ConformsToShape(node, shape) => self.conforms_to_shape(node, shape, focus, scope),
            Expr::Sparql(function, arguments) => {
                self.sparql_function(function, arguments, focus, scope)
            }
            Expr::CallList {
                function,
                arguments,
            } => self.call_list(*function, arguments, focus, scope),
            Expr::CallNamed {
                function,
                arguments,
            } => {
                let body = self.body(*function)?;
                self.eval(body, focus, Scope::Named(arguments))
            }
            Expr::Select(query) => self.eval_query(query, focus, scope),
        }
    }

    /// The focus node, which an evaluation outside of validation may lack.
    fn focus<'f>(focus: Option<&'f Term>, what: &str) -> Check<&'f Term> {
        focus.ok_or_else(|| failure(format!("{what} needs a focus node, and there is none")))
    }

    /// `shnex:var`
    fn var(name: &str, focus: Option<&Term>, scope: Scope<'_>) -> Check<Vec<Term>> {
        if name == "focusNode" {
            return Ok(vec![Self::focus(focus, "shnex:var \"focusNode\"")?.clone()]);
        }
        let Scope::Vars(variables) = scope else {
            return Ok(Vec::new());
        };
        Ok(variables
            .iter()
            .find(|(variable, _)| *variable == name)
            .map(|(_, term)| (*term).clone())
            .into_iter()
            .collect())
    }

    /// `shnex:arg`: an argument of the custom function whose body is being
    /// evaluated.
    fn arg(&mut self, key: &ArgKey, focus: Option<&Term>, scope: Scope<'_>) -> Check<Vec<Term>> {
        match (key, scope) {
            // Already evaluated by the caller.
            (ArgKey::Index(index), Scope::List(arguments)) => Ok(arguments
                .get(*index)
                .and_then(Clone::clone)
                .into_iter()
                .collect()),
            // The argument is the caller's expression, which does not see
            // the variables of either side.
            (ArgKey::Name(parameter), Scope::Named(arguments)) => {
                match arguments.iter().find(|(name, _)| name == parameter) {
                    Some((_, expr)) => self.eval(expr, focus, Scope::Empty),
                    None => Ok(Vec::new()),
                }
            }
            _ => Ok(Vec::new()),
        }
    }

    /// The input nodes of a function that works on `shnex:nodes` or, without
    /// it, on the focus node.
    fn input(
        &mut self,
        nodes: Option<&Expr>,
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Term>> {
        match nodes {
            Some(nodes) => self.eval(nodes, focus, scope),
            None => Ok(vec![
                Self::focus(focus, "an expression without shnex:nodes")?.clone(),
            ]),
        }
    }

    /// The nodes that conform to a shape, in their order, up to `limit`.
    fn conforming(&mut self, nodes: Vec<Term>, shape: ShapeId, limit: usize) -> Check<Vec<Term>> {
        let mut output = Vec::new();
        for node in nodes {
            if output.len() >= limit {
                break;
            }
            if self.conforms(shape, &node, true)? {
                output.push(node);
            }
        }
        Ok(output)
    }

    /// `shnex:pathValues`, with the node to start from.
    fn path_values_from(
        &mut self,
        path: &Path,
        from: Option<&Expr>,
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Term>> {
        let start = match from {
            None => Self::focus(focus, "shnex:pathValues without shnex:focusNode")?.clone(),
            Some(from) => {
                let mut nodes = self.eval(from, focus, scope)?;
                match nodes.len() {
                    0 => return Ok(Vec::new()),
                    1 => nodes.remove(0),
                    n => {
                        return Err(failure(format!(
                            "shnex:focusNode produced {n} nodes, but a path starts at one"
                        )));
                    }
                }
            }
        };
        self.path_values(path, &start)
    }

    /// The value nodes of a path at a node: what the data graph holds, plus
    /// what the property shapes for that predicate derive with `sh:values`
    /// and, if there is still nothing, `sh:defaultValue`.
    pub(super) fn path_values(&mut self, path: &Path, node: &Term) -> Check<Vec<Term>> {
        let mut values = path.eval(self.data, node);
        let shapes = self.shapes;
        let candidates = match path {
            Path::Predicate(predicate) => shapes.derived.get(predicate),
            _ => None,
        };
        if let Some(candidates) = candidates {
            let mut applicable = Vec::new();
            for &id in candidates {
                if self.is_focus_node_of(id, node)? {
                    let shape = &shapes.shapes[id];
                    if let Some(problem) = &shape.problem {
                        return Err(problem_failure(problem).located(&shape.node, None));
                    }
                    // A deactivated shape derives nothing.
                    if let Some(deactivated) = &shape.deactivated {
                        if self.eval_flag(deactivated, node)? {
                            continue;
                        }
                    }
                    applicable.push(id);
                }
            }
            for &id in &applicable {
                if let Some(expr) = &shapes.shapes[id].values {
                    values.extend(self.eval(expr, Some(node), Scope::Empty)?);
                }
            }
            if values.is_empty() {
                for &id in &applicable {
                    if let Some(expr) = &shapes.shapes[id].default_value {
                        values.extend(self.eval(expr, Some(node), Scope::Empty)?);
                    }
                }
            }
        }
        Ok(ordered(values))
    }

    /// True if validation would use the node as a focus node of the property
    /// shape: it is a target of the shape, or of a node shape that has the
    /// shape as one of its `sh:property` values.
    fn is_focus_node_of(&mut self, id: ShapeId, node: &Term) -> Check<bool> {
        if self.targets(id)?.contains(node) {
            return Ok(true);
        }
        let shapes = self.shapes;
        for &parent in &shapes.parents[id] {
            if shapes.shapes[parent].path.is_none() && self.targets(parent)?.contains(node) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `shnex:intersection`: the nodes every member produces, once each, in
    /// the order of the first member.
    fn intersection(
        &mut self,
        members: &[Expr],
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Term>> {
        let Some((first, rest)) = members.split_first() else {
            return Ok(Vec::new());
        };
        let mut output = distinct(self.eval(first, focus, scope)?);
        for member in rest {
            let other: HashSet<Term> = self.eval(member, focus, scope)?.into_iter().collect();
            output.retain(|node| other.contains(node));
        }
        Ok(output)
    }

    /// `shnex:orderBy`: the nodes sorted by the first node the key
    /// expression produces for each.
    fn order_by(
        &mut self,
        nodes: &Expr,
        key: &Expr,
        descending: bool,
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Term>> {
        let input = self.eval(nodes, focus, scope)?;
        let mut keys = Vec::with_capacity(input.len());
        for node in &input {
            keys.push(self.eval(key, Some(node), scope)?.into_iter().next());
        }
        let mut output = if input.len() > 1 {
            let order = self.query(|engine, data| engine.order(data, &keys))?;
            order.into_iter().map(|i| input[i].clone()).collect()
        } else {
            input
        };
        if descending {
            output.reverse();
        }
        Ok(output)
    }

    /// `shnex:min`, `shnex:max` and `shnex:sum`, with the semantics of the
    /// SPARQL aggregates.
    fn aggregate(
        &mut self,
        aggregate: Aggregate,
        inner: &Expr,
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Term>> {
        let input = self.eval(inner, focus, scope)?;
        if input.is_empty() {
            return Ok(match aggregate {
                Aggregate::Sum => vec![integer(0)],
                Aggregate::Min | Aggregate::Max => Vec::new(),
            });
        }
        match self.query(|engine, data| engine.aggregate(data, aggregate, &input))? {
            Some(result) => Ok(vec![result]),
            None => Err(failure(format!(
                "{} is not defined for these nodes",
                match aggregate {
                    Aggregate::Min => "the minimum",
                    Aggregate::Max => "the maximum",
                    Aggregate::Sum => "the sum",
                }
            ))),
        }
    }

    /// `shnex:instancesOf`: the instances of the classes the expression
    /// produces.
    fn instances_of_classes(
        &mut self,
        classes: &Expr,
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Term>> {
        let classes = self.eval(classes, focus, scope)?;
        if let Some(other) = classes.iter().find(|class| !class.is_named_node()) {
            return Err(failure(format!(
                "shnex:instancesOf needs classes that are IRIs, got {other}"
            )));
        }
        let mut instances = TermSet::new();
        for class in &classes {
            instances.extend(self.instances_of(class));
        }
        Ok(ordered(instances))
    }

    /// Evaluates the arguments of a list parameter function, each of which
    /// stands for at most one node.
    ///
    /// A failure of the evaluation is kept as the state of that argument,
    /// because some functions go on without it.
    fn arguments(
        &mut self,
        arguments: &[&Expr],
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Argument>> {
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            values.push(match self.eval(argument, focus, scope) {
                Ok(mut nodes) => match nodes.len() {
                    0 => Argument::Unbound,
                    1 => Argument::Value(nodes.remove(0)),
                    n => Argument::Failed(failure(format!(
                        "an argument of a list parameter function produced {n} nodes instead of one"
                    ))),
                },
                Err(failure) if is_evaluation_failure(&failure) => Argument::Failed(failure),
                Err(failure) => return Err(failure),
            });
        }
        Ok(values)
    }

    /// `shnex:conformsToShape ( node shape )`
    fn conforms_to_shape(
        &mut self,
        node: &Expr,
        shape: &Expr,
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Term>> {
        let arguments = self.arguments(&[node, shape], focus, scope)?;
        let Some(values) = all_values(arguments)? else {
            return Ok(Vec::new());
        };
        let [node, shape] = values.as_slice() else {
            return Ok(Vec::new());
        };
        let id = self
            .shapes
            .by_node
            .get(shape)
            .copied()
            .filter(|_| shape.is_named_node())
            .ok_or_else(|| {
                failure(format!(
                    "shnex:conformsToShape needs the IRI of a shape, got {shape}"
                ))
            })?;
        Ok(vec![boolean(self.conforms(id, node, true)?)])
    }

    /// One of the `sparql:` functions.
    fn sparql_function(
        &mut self,
        function: &SparqlFunction,
        arguments: &[Expr],
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Term>> {
        let expressions: Vec<&Expr> = arguments.iter().collect();
        let arguments = self.arguments(&expressions, focus, scope)?;
        let result = if function.handles_unbound {
            // An argument in error and an argument without a value are both
            // errors for SPARQL, which these functions know how to treat.
            let values: Vec<Option<&Term>> = arguments
                .iter()
                .map(|argument| match argument {
                    Argument::Value(term) => Some(term),
                    Argument::Unbound | Argument::Failed(_) => None,
                })
                .collect();
            self.query(|engine, data| engine.call(data, function, &values))?
        } else {
            let Some(values) = all_values(arguments)? else {
                return Ok(Vec::new());
            };
            let values: Vec<Option<&Term>> = values.iter().map(Some).collect();
            self.query(|engine, data| engine.call(data, function, &values))?
        };
        match result {
            Some(result) => Ok(vec![result]),
            None => Err(failure(format!(
                "sparql:{} produced an error",
                function.name
            ))),
        }
    }

    /// The body of a custom function, or the failure that says why it
    /// cannot be used.
    fn body(&self, function: FunctionId) -> Check<&'a Expr> {
        let shapes: &'a Compiled = self.shapes;
        shapes.functions[function]
            .body
            .as_ref()
            .map_err(problem_failure)
    }

    /// A custom list parameter function called from a node expression.
    fn call_list(
        &mut self,
        function: FunctionId,
        arguments: &[Expr],
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Term>> {
        let expressions: Vec<&Expr> = arguments.iter().collect();
        let arguments = self.arguments(&expressions, focus, scope)?;
        let Some(values) = all_values(arguments)? else {
            return Ok(Vec::new());
        };
        let values: Vec<Option<Term>> = values.into_iter().map(Some).collect();
        let body = self.body(function)?;
        let output = self.eval(body, focus, Scope::List(&values))?;
        if output.len() > 1 {
            return Err(failure(format!(
                "the body of list parameter function {} produced {} nodes instead of at most one",
                self.shapes.functions[function].iri,
                output.len()
            )));
        }
        Ok(output)
    }

    /// A custom list parameter function called from a SPARQL query: the
    /// focus node is the function itself, and the result is the only node
    /// the body produces.
    fn call_from_query(
        &mut self,
        function: FunctionId,
        arguments: &[Option<Term>],
    ) -> Check<Option<Term>> {
        if self.function_depth > MAX_FUNCTION_NESTING {
            return Err(fail(
                FailureKind::ResourceLimit,
                format!(
                    "functions call each other through queries more than {MAX_FUNCTION_NESTING} levels deep"
                ),
            ));
        }
        let focus = Term::NamedNode(self.shapes.functions[function].iri.clone());
        let body = self.body(function)?;
        let mut output = self.eval(body, Some(&focus), Scope::List(arguments))?;
        Ok(match output.len() {
            1 => Some(output.remove(0)),
            _ => None,
        })
    }

    /// The query engine of this run, with the functions the shapes graph
    /// declares for queries.
    fn engine(&mut self) -> Rc<Engine> {
        if let Some(engine) = &self.engine {
            return Rc::clone(engine);
        }
        let shapes = self.shapes;
        let mut functions: Vec<(NamedNode, CustomFunction)> = Vec::new();
        for (id, function) in shapes.functions.iter().enumerate() {
            if !shapes
                .function_index
                .declared
                .contains_key(function.iri.as_str())
            {
                continue;
            }
            // The evaluator keeps the function for as long as it lives, so
            // the function owns what it needs and starts a run of its own.
            let data = self.data.clone();
            let shared = Arc::clone(self.shared);
            let options = self.options.clone();
            let pending = Arc::clone(&self.pending);
            let depth = self.function_depth + 1;
            let call: CustomFunction = Box::new(move |arguments| {
                let mut run = Run::new(&data, &shared, &options);
                run.function_depth = depth;
                match run.call_from_query(id, arguments) {
                    Ok(result) => result,
                    Err(failure) => {
                        // For the query, any failure is an error of the
                        // call. One that is more than that is kept for the
                        // run that started the query.
                        if !is_evaluation_failure(&failure) {
                            if let Ok(mut slot) = pending.lock() {
                                slot.get_or_insert(failure);
                            }
                        }
                        None
                    }
                }
            });
            functions.push((function.iri.clone(), call));
        }
        let engine = Rc::new(Engine::new(functions, self.scope.clone()));
        self.engine = Some(Rc::clone(&engine));
        engine
    }

    /// Runs something on the query engine.
    pub(super) fn query<T>(
        &mut self,
        run: impl FnOnce(&Engine, &Graph) -> Result<T, String>,
    ) -> Check<T> {
        let engine = self.engine();
        let result = run(&engine, self.data);
        let pending = self.pending.lock().ok().and_then(|mut slot| slot.take());
        if let Some(failure) = pending {
            return Err(failure);
        }
        result.map_err(query_failure)
    }

    /// Validates the value nodes against `sh:expression` or
    /// `sh:nodeByExpression`.
    pub(super) fn execute_expression(&mut self, cx: &Context<'_>, sink: &mut Sink<'_>) -> Check {
        match &cx.constraint.kind {
            ConstraintKind::Expression(constraint) => {
                for value in cx.values {
                    let scope = [("value", value)];
                    let output =
                        self.eval(&constraint.expr, Some(cx.focus), Scope::Vars(&scope))?;
                    if !matches!(output.as_slice(), [only] if literal::is_true(only)) {
                        self.emit_finding(
                            sink,
                            cx.shape,
                            cx.constraint,
                            cx.focus,
                            Finding {
                                value: Some(value),
                                source_constraint: Some(&constraint.node),
                                source_constraint_copy: &constraint.copy,
                                ..Finding::default()
                            },
                        );
                    }
                }
                Ok(())
            }
            ConstraintKind::NodeByExpression(expr) => {
                for value in cx.values {
                    for shape in self.eval(expr, Some(value), Scope::Empty)? {
                        self.node_by_expression(cx, sink, value, &shape)?;
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// One shape that `sh:nodeByExpression` produced for a value node.
    fn node_by_expression(
        &mut self,
        cx: &Context<'_>,
        sink: &mut Sink<'_>,
        value: &Term,
        shape: &Term,
    ) -> Check {
        let id = self
            .shapes
            .by_node
            .get(shape)
            .copied()
            .filter(|_| shape.is_named_node())
            .ok_or_else(|| {
                fail(
                    FailureKind::IllFormedShapesGraph,
                    format!(
                        "sh:nodeByExpression produced {shape}, which is not the IRI of a shape in the shapes graph"
                    ),
                )
            })?;
        if !self.conforms(id, value, false)? {
            let details = self.details(sink, id, value);
            self.emit_finding(
                sink,
                cx.shape,
                cx.constraint,
                cx.focus,
                Finding {
                    value: Some(value),
                    details,
                    source_constraint: Some(shape),
                    ..Finding::default()
                },
            );
        }
        Ok(())
    }
}
