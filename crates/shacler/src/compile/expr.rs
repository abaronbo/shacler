//! Compiling node expressions: the function library of SHACL 1.2 Node
//! Expressions, custom functions declared in the shapes graph, and the two
//! constraint components that take an expression.

use std::collections::{HashMap, HashSet};

use super::sparql::{NO_SPARQL, Prefixes, located, query_text, sorted};
use super::{Builder, local, subclasses};
use crate::ir::{
    ArgKey, ConstraintKind, Expr, ExpressionConstraint, Function, FunctionId, FunctionIndex,
    Problem, ShapeId,
};
use crate::literal;
use crate::path::Path;
use crate::rdf::{Graph, NamedNode, NamedOrBlankNode, Term, Triple, is_iri};
use crate::sparql::{self, Aggregate, Form, SparqlFunction};
use crate::vocab::{rdf, sh, shnex, sparql as sparql_ns, xsd};

/// How deeply node expressions may nest in the shapes graph.
const MAX_NESTING: usize = 128;

/// The key parameters of the built-in named parameter functions.
const NAMED_KEYS: [&str; 22] = [
    shnex::VAR,
    shnex::ARG,
    shnex::PATH_VALUES,
    shnex::EXISTS,
    shnex::IF,
    shnex::DISTINCT,
    shnex::INTERSECTION,
    shnex::CONCAT,
    shnex::REMOVE,
    shnex::FILTER_SHAPE,
    shnex::LIMIT,
    shnex::OFFSET,
    shnex::ORDER_BY,
    shnex::FLAT_MAP,
    shnex::FIND_FIRST,
    shnex::MATCH_ALL,
    shnex::COUNT,
    shnex::MIN,
    shnex::MAX,
    shnex::SUM,
    shnex::INSTANCES_OF,
    shnex::NODES_MATCHING,
];

/// Properties whose value is a shape: a node used with one of them is a
/// shape even if nothing else says so.
pub(super) const SHAPE_PARAMETERS: [&str; 4] = [
    shnex::FILTER_SHAPE,
    shnex::FIND_FIRST,
    shnex::MATCH_ALL,
    shnex::NODES_MATCHING,
];

fn ill(message: impl Into<String>) -> Problem {
    Problem::IllFormed(message.into())
}

/// An IRI for a message: prefixed where the namespace is well known.
fn name(iri: &str) -> String {
    if let Some(local) = iri.strip_prefix(shnex::NS) {
        return format!("shnex:{local}");
    }
    if let Some(local) = iri.strip_prefix(sparql_ns::NS) {
        return format!("sparql:{local}");
    }
    local(iri)
}

/// True for a property that names a built-in function.
fn is_built_in_key(predicate: &str) -> bool {
    NAMED_KEYS.contains(&predicate)
        || predicate == shnex::CONFORMS_TO_SHAPE
        || predicate.starts_with(sparql_ns::NS)
        || predicate == sh::SELECT
        || predicate == sh::SPARQL_EXPR
        || predicate == rdf::FIRST
        || predicate == rdf::REST
}

/// The triples that describe a node in the results graph: none for an IRI or
/// literal, and for a blank node the triples reached from it through blank
/// nodes.
pub(super) fn deep_copy(graph: &Graph, node: &Term) -> Vec<Triple> {
    let mut triples = Vec::new();
    let mut seen = HashSet::new();
    let mut queue = vec![node.clone()];
    while let Some(current) = queue.pop() {
        let Term::BlankNode(subject) = &current else {
            continue;
        };
        if !seen.insert(current.clone()) {
            continue;
        }
        for (predicate, object) in graph.outgoing(&current) {
            if object.is_blank_node() {
                queue.push(object.clone());
            }
            triples.push(Triple::new(
                NamedOrBlankNode::BlankNode(subject.clone()),
                predicate,
                object,
            ));
        }
    }
    // The graph index has no stable order.
    triples.sort_by_cached_key(Triple::to_string);
    triples
}

/// A custom function as the shapes graph declares it, before its body is
/// compiled.
pub(super) struct Declaration {
    iri: NamedNode,
    body: Option<Term>,
}

/// Finds the custom functions of a shapes graph: the IRIs that are instances
/// of one of the two function classes and have a `sh:bodyExpression`.
///
/// Declarations without a body are left out: they describe built-in
/// functions.
pub(super) fn declarations(graph: &Graph) -> (FunctionIndex, Vec<Declaration>) {
    let mut index = FunctionIndex::default();
    let mut found = Vec::new();
    for (class, list) in [
        (sh::LIST_PARAMETER_EXPRESSION_FUNCTION, true),
        (sh::NAMED_PARAMETER_EXPRESSION_FUNCTION, false),
    ] {
        let mut nodes = HashSet::new();
        for class in &subclasses(graph, &[class]) {
            nodes.extend(graph.subjects(rdf::TYPE, class));
        }
        for node in sorted(nodes.into_iter().collect()) {
            let Term::NamedNode(iri) = &node else {
                continue;
            };
            let bodies = graph.objects(&node, sh::BODY_EXPRESSION);
            if bodies.is_empty() || found.iter().any(|d: &Declaration| d.iri == *iri) {
                continue;
            }
            let id = found.len();
            let mut problem: Option<String> = None;
            let mut body = None;
            match bodies.as_slice() {
                [only] => body = Some(only.clone()),
                _ => problem = Some("more than one value for sh:bodyExpression".to_owned()),
            }
            let mut optional = Vec::new();
            let mut parameters = Vec::new();
            let mut keys = Vec::new();
            for declaration in sorted(graph.objects(&node, sh::PARAMETER)) {
                let is_optional = graph
                    .objects(&declaration, sh::OPTIONAL)
                    .iter()
                    .any(literal::is_true);
                let paths = graph.objects(&declaration, sh::PATH);
                let [Term::NamedNode(path)] = paths.as_slice() else {
                    // The parameters of a list parameter function are
                    // documentation; those of a named one are its interface.
                    if !list {
                        problem.get_or_insert_with(|| {
                            format!(
                                "parameter declaration {declaration} needs exactly one sh:path, an IRI"
                            )
                        });
                    }
                    continue;
                };
                if list {
                    let position = path
                        .as_str()
                        .strip_prefix(shnex::ARG)
                        .and_then(|digits| digits.parse::<usize>().ok());
                    if let Some(position) = position.filter(|p| *p < 1024) {
                        if optional.len() <= position {
                            optional.resize(position + 1, false);
                        }
                        optional[position] = is_optional;
                    }
                } else {
                    let is_key = graph
                        .objects(&declaration, sh::KEY_PARAMETER)
                        .iter()
                        .any(literal::is_true);
                    if is_key {
                        keys.push(path.clone());
                    }
                    parameters.push(path.clone());
                }
            }
            if list {
                // A built-in function keeps its meaning.
                if !is_built_in_key(iri.as_str()) {
                    index.list.insert(iri.as_str().to_owned(), id);
                }
                if problem.is_none() && !sparql::is_built_in(iri.as_str()) {
                    index.declared.insert(iri.as_str().to_owned(), optional);
                }
            } else {
                if keys.is_empty() {
                    problem.get_or_insert_with(|| {
                        "a named parameter function needs a parameter with sh:keyParameter true"
                            .to_owned()
                    });
                }
                for key in &keys {
                    if is_built_in_key(key.as_str())
                        || index.list.contains_key(key.as_str())
                        || index
                            .keys
                            .get(key.as_str())
                            .is_some_and(|other| *other != id)
                    {
                        problem.get_or_insert_with(|| {
                            format!(
                                "the key parameter {} is already the key of another function",
                                name(key.as_str())
                            )
                        });
                    } else {
                        index.keys.insert(key.as_str().to_owned(), id);
                    }
                }
                index.parameters.insert(id, parameters);
            }
            if let Some(problem) = problem {
                index.problems.insert(id, problem);
            }
            found.push(Declaration {
                iri: iri.clone(),
                body,
            });
        }
    }
    // A key parameter must not be a list parameter function either, whichever
    // was declared first.
    let clashes: Vec<(String, FunctionId)> = index
        .keys
        .iter()
        .filter(|(key, _)| index.list.contains_key(key.as_str()))
        .map(|(key, id)| (key.clone(), *id))
        .collect();
    for (key, id) in clashes {
        index.keys.remove(&key);
        index.problems.entry(id).or_insert_with(|| {
            format!(
                "the key parameter {} is also a list parameter function",
                name(&key)
            )
        });
    }
    (index, found)
}

/// The properties of a blank node that is a function call.
struct Call<'c> {
    node: &'c Term,
    properties: HashMap<String, Vec<Term>>,
}

impl Call<'_> {
    /// The single value of a property, if it has one.
    fn one(&self, predicate: &str) -> Result<Option<&Term>, Problem> {
        match self.properties.get(predicate).map(Vec::as_slice) {
            None | Some([]) => Ok(None),
            Some([only]) => Ok(Some(only)),
            Some(_) => Err(ill(format!(
                "node expression {} has more than one value for {}",
                self.node,
                name(predicate)
            ))),
        }
    }

    /// The value of a property the function cannot do without.
    fn required(&self, predicate: &str, key: &str) -> Result<&Term, Problem> {
        self.one(predicate)?.ok_or_else(|| {
            ill(format!(
                "a {} expression needs {}",
                name(key),
                name(predicate)
            ))
        })
    }

    /// Checks that the node has no properties besides the ones of its
    /// function. `rdf:type` is tolerated.
    fn only(&self, allowed: &[&str]) -> Result<(), Problem> {
        let mut others: Vec<&str> = self
            .properties
            .keys()
            .map(String::as_str)
            .filter(|p| !allowed.contains(p) && *p != rdf::TYPE)
            .collect();
        others.sort_unstable();
        match others.first() {
            None => Ok(()),
            Some(other) => Err(ill(format!(
                "node expression {} has the property {}, which its function {} does not have",
                self.node,
                name(other),
                name(allowed[0])
            ))),
        }
    }
}

/// Compiles node expressions of one shapes graph.
pub(crate) struct ExprCompiler<'a> {
    pub graph: &'a Graph,
    pub by_node: &'a HashMap<Term, ShapeId>,
    pub prefixes: &'a Prefixes<'a>,
    pub functions: &'a FunctionIndex,
}

impl ExprCompiler<'_> {
    /// Compiles the node expression at `node`.
    pub fn compile(&self, node: &Term) -> Result<Expr, Problem> {
        self.expr(node, &mut Vec::new())
    }

    /// Compiles the bodies of the declared functions.
    pub(super) fn functions(&self, declarations: Vec<Declaration>) -> Vec<Function> {
        declarations
            .into_iter()
            .enumerate()
            .map(|(id, declaration)| {
                let body = match (self.functions.problems.get(&id), &declaration.body) {
                    (Some(problem), _) => Err(ill(problem.clone())),
                    (None, Some(body)) => self.compile(body),
                    (None, None) => Err(ill("no sh:bodyExpression")),
                };
                Function {
                    body: body.map_err(|problem| {
                        let place = format!("function {}", declaration.iri);
                        match problem {
                            Problem::IllFormed(m) => Problem::IllFormed(format!("{place}: {m}")),
                            Problem::Unsupported(m) => {
                                Problem::Unsupported(format!("{place}: {m}"))
                            }
                        }
                    }),
                    iri: declaration.iri,
                }
            })
            .collect()
    }

    /// `active` holds the blank nodes that are being compiled, outermost
    /// first: an expression must not contain itself.
    fn expr(&self, node: &Term, active: &mut Vec<Term>) -> Result<Expr, Problem> {
        if !node.is_blank_node() {
            return Ok(Expr::Constant(node.clone()));
        }
        let outgoing = self.graph.outgoing(node);
        if outgoing.is_empty() {
            return Ok(Expr::Empty);
        }
        if active.contains(node) {
            return Err(ill(format!("node expression {node} contains itself")));
        }
        if active.len() >= MAX_NESTING {
            return Err(ill(format!(
                "node expressions are nested more than {MAX_NESTING} levels deep"
            )));
        }
        let mut properties: HashMap<String, Vec<Term>> = HashMap::new();
        for (predicate, object) in outgoing {
            properties
                .entry(predicate.into_string())
                .or_default()
                .push(object);
        }
        active.push(node.clone());
        let result = self.call(&Call { node, properties }, active);
        active.pop();
        result
    }

    fn boxed(&self, node: &Term, active: &mut Vec<Term>) -> Result<Box<Expr>, Problem> {
        self.expr(node, active).map(Box::new)
    }

    fn optional(
        &self,
        node: Option<&Term>,
        active: &mut Vec<Term>,
    ) -> Result<Option<Box<Expr>>, Problem> {
        node.map(|node| self.boxed(node, active)).transpose()
    }

    /// The members of a property whose value is a list of expressions.
    fn members(
        &self,
        key: &str,
        list: &Term,
        active: &mut Vec<Term>,
    ) -> Result<Vec<Expr>, Problem> {
        let members = self
            .graph
            .list(list)
            .ok_or_else(|| ill(format!("{} must be a well-formed list", name(key))))?;
        members.iter().map(|m| self.expr(m, active)).collect()
    }

    /// The arguments of a list parameter function: the members of a list, or
    /// a single argument written without one.
    fn arguments(&self, object: &Term, active: &mut Vec<Term>) -> Result<Vec<Expr>, Problem> {
        let members = match self.graph.list(object) {
            Some(members) if !object.is_named_node() || is_iri(object, rdf::NIL) => members,
            _ => vec![object.clone()],
        };
        members.iter().map(|m| self.expr(m, active)).collect()
    }

    fn shape(&self, key: &str, node: &Term) -> Result<ShapeId, Problem> {
        self.by_node
            .get(node)
            .copied()
            .ok_or_else(|| ill(format!("{} must be a shape, got {node}", name(key))))
    }

    /// A count for `shnex:limit` or `shnex:offset`.
    fn count(key: &str, value: &Term) -> Result<usize, Problem> {
        let is_integer = matches!(value, Term::Literal(l) if l.datatype().as_str() == xsd::INTEGER);
        literal::integer_value(value)
            .filter(|_| is_integer)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| {
                ill(format!(
                    "{} must be a non-negative xsd:integer, got {value}",
                    name(key)
                ))
            })
    }

    /// Finds the function of a call and compiles the call.
    fn call(&self, call: &Call<'_>, active: &mut Vec<Term>) -> Result<Expr, Problem> {
        let has = |predicate: &str| call.properties.contains_key(predicate);
        if has(rdf::FIRST) || has(rdf::REST) {
            return self.list(call);
        }
        if has(sh::SELECT) || has(sh::SPARQL_EXPR) {
            return self.query(call);
        }
        let mut built_in: Vec<&str> = call
            .properties
            .keys()
            .map(String::as_str)
            .filter(|p| {
                NAMED_KEYS.contains(p)
                    || *p == shnex::CONFORMS_TO_SHAPE
                    || p.starts_with(sparql_ns::NS)
            })
            .collect();
        built_in.sort_unstable();
        let mut custom: Vec<(FunctionId, &str, bool)> = call
            .properties
            .keys()
            .filter_map(|p| {
                let functions = self.functions;
                functions
                    .list
                    .get(p)
                    .map(|id| (*id, p.as_str(), true))
                    .or_else(|| functions.keys.get(p).map(|id| (*id, p.as_str(), false)))
            })
            .collect();
        custom.sort_unstable();
        custom.dedup_by_key(|(id, _, _)| *id);
        match (built_in.as_slice(), custom.as_slice()) {
            ([key], []) => self.built_in(call, key, active),
            ([], [(id, key, list)]) => self.custom(call, *id, key, *list, active),
            ([], []) => Err(ill(format!(
                "{} is not a node expression: none of its properties is the key of a function",
                call.node
            ))),
            _ => {
                let mut keys: Vec<String> = built_in.iter().map(|k| name(k)).collect();
                keys.extend(custom.iter().map(|(_, k, _)| name(k)));
                Err(ill(format!(
                    "node expression {} has the keys of more than one function: {}",
                    call.node,
                    keys.join(", ")
                )))
            }
        }
    }

    /// A list expression: a list of constants.
    fn list(&self, call: &Call<'_>) -> Result<Expr, Problem> {
        call.only(&[rdf::FIRST, rdf::REST])?;
        let members = self.graph.list(call.node).ok_or_else(|| {
            ill(format!(
                "list expression {} is not a well-formed list",
                call.node
            ))
        })?;
        if let Some(member) = members.iter().find(|m| m.is_blank_node()) {
            return Err(ill(format!(
                "the members of a list expression must be IRIs, literals or triple terms, got {member}"
            )));
        }
        Ok(Expr::List(members))
    }

    /// `[ sh:select "..." ]` or `[ sh:sparqlExpr "..." ]`.
    fn query(&self, call: &Call<'_>) -> Result<Expr, Problem> {
        if !sparql::AVAILABLE {
            return Err(Problem::Unsupported(NO_SPARQL.to_owned()));
        }
        let key = if call.properties.contains_key(sh::SELECT) {
            sh::SELECT
        } else {
            sh::SPARQL_EXPR
        };
        call.only(&[key, sh::PREFIXES])?;
        let text = match key {
            sh::SELECT => call.one(key)?.and_then(query_text).map(str::to_owned),
            _ => call
                .one(key)?
                .and_then(query_text)
                .map(|e| format!("SELECT ({e} AS ?result) WHERE {{}}")),
        };
        let Some(text) = text else {
            return Err(ill(format!(
                "a SPARQL node expression needs exactly one {}, a string",
                local(key)
            )));
        };
        let parsed = self
            .prefixes
            .parse(call.node, &text, Form::Select, &["this"]);
        match parsed {
            Ok(query) if query.projected().len() == 1 => Ok(Expr::Select(Box::new(query))),
            Ok(_) => Err(ill(
                "the query of a select expression must have exactly one variable in its SELECT clause",
            )),
            Err(e) => {
                let e = located(e, local(key));
                Err(if e.unsupported {
                    Problem::Unsupported(e.message)
                } else {
                    Problem::IllFormed(e.message)
                })
            }
        }
    }

    /// A call of a function from the node expression library.
    fn built_in(
        &self,
        call: &Call<'_>,
        key: &str,
        active: &mut Vec<Term>,
    ) -> Result<Expr, Problem> {
        if key == shnex::CONFORMS_TO_SHAPE || key.starts_with(sparql_ns::NS) {
            return self.list_function(call, key, active);
        }
        let value = call.required(key, key)?;
        // The functions with one argument, which is an expression.
        let unary: Option<fn(Box<Expr>) -> Expr> = match key {
            shnex::EXISTS => Some(Expr::Exists),
            shnex::DISTINCT => Some(Expr::Distinct),
            shnex::COUNT => Some(Expr::Count),
            shnex::INSTANCES_OF => Some(Expr::InstancesOf),
            shnex::MIN => Some(|e| Expr::Aggregate(Aggregate::Min, e)),
            shnex::MAX => Some(|e| Expr::Aggregate(Aggregate::Max, e)),
            shnex::SUM => Some(|e| Expr::Aggregate(Aggregate::Sum, e)),
            _ => None,
        };
        let needs_sparql = matches!(key, shnex::MIN | shnex::MAX | shnex::SUM | shnex::ORDER_BY);
        if needs_sparql && !sparql::AVAILABLE {
            return Err(Problem::Unsupported(format!(
                "{} needs SPARQL: {NO_SPARQL}",
                name(key)
            )));
        }
        if let Some(unary) = unary {
            call.only(&[key])?;
            return Ok(unary(self.boxed(value, active)?));
        }
        // The functions that transform the nodes of shnex:nodes.
        let with_nodes = |required: bool, active: &mut Vec<Term>| {
            call.only(&[key, shnex::NODES])?;
            let nodes = match required {
                true => Some(call.required(shnex::NODES, key)?),
                false => call.one(shnex::NODES)?,
            };
            self.optional(nodes, active)
        };
        let missing = || ill(format!("a {} expression needs shnex:nodes", name(key)));
        match key {
            shnex::VAR => {
                call.only(&[key])?;
                match value {
                    Term::Literal(l)
                        if l.datatype().as_str() == xsd::STRING && !l.value().is_empty() =>
                    {
                        Ok(Expr::Var(l.value().to_owned()))
                    }
                    other => Err(ill(format!(
                        "shnex:var must be a non-empty string, got {other}"
                    ))),
                }
            }
            shnex::ARG => {
                call.only(&[key])?;
                match value {
                    Term::NamedNode(iri) => Ok(Expr::Arg(ArgKey::Name(iri.clone()))),
                    other => Self::count(key, other).map(|n| Expr::Arg(ArgKey::Index(n))).map_err(
                        |_| {
                            ill(format!(
                                "shnex:arg must be an IRI or a non-negative xsd:integer, got {other}"
                            ))
                        },
                    ),
                }
            }
            shnex::PATH_VALUES => {
                call.only(&[key, shnex::FOCUS_NODE])?;
                let path = Path::parse(self.graph, value)
                    .map_err(|e| ill(format!("shnex:pathValues: {e}")))?;
                let focus = self.optional(call.one(shnex::FOCUS_NODE)?, active)?;
                Ok(Expr::PathValues { path, focus })
            }
            shnex::IF => {
                call.only(&[key, shnex::THEN, shnex::ELSE])?;
                let then = self.optional(call.one(shnex::THEN)?, active)?;
                let otherwise = self.optional(call.one(shnex::ELSE)?, active)?;
                if then.is_none() && otherwise.is_none() {
                    return Err(ill("a shnex:if expression needs shnex:then or shnex:else"));
                }
                Ok(Expr::If {
                    condition: self.boxed(value, active)?,
                    then,
                    otherwise,
                })
            }
            shnex::INTERSECTION => {
                call.only(&[key])?;
                Ok(Expr::Intersection(self.members(key, value, active)?))
            }
            shnex::CONCAT => {
                call.only(&[key])?;
                Ok(Expr::Concat(self.members(key, value, active)?))
            }
            shnex::REMOVE => Ok(Expr::Remove {
                nodes: with_nodes(true, active)?.ok_or_else(missing)?,
                remove: self.boxed(value, active)?,
            }),
            shnex::FILTER_SHAPE => Ok(Expr::FilterShape {
                nodes: with_nodes(true, active)?.ok_or_else(missing)?,
                shape: self.shape(key, value)?,
            }),
            shnex::LIMIT => Ok(Expr::Limit {
                nodes: with_nodes(true, active)?.ok_or_else(missing)?,
                limit: Self::count(key, value)?,
            }),
            shnex::OFFSET => Ok(Expr::Offset {
                nodes: with_nodes(true, active)?.ok_or_else(missing)?,
                offset: Self::count(key, value)?,
            }),
            shnex::ORDER_BY => {
                call.only(&[key, shnex::NODES, shnex::DESC])?;
                let descending = match call.one(shnex::DESC)? {
                    None => false,
                    Some(desc) if literal::boolean_value(desc).is_some() => literal::is_true(desc),
                    Some(other) => {
                        return Err(ill(format!("shnex:desc must be a boolean, got {other}")));
                    }
                };
                Ok(Expr::OrderBy {
                    nodes: self.boxed(call.required(shnex::NODES, key)?, active)?,
                    key: self.boxed(value, active)?,
                    descending,
                })
            }
            shnex::FLAT_MAP => Ok(Expr::FlatMap {
                nodes: with_nodes(false, active)?,
                map: self.boxed(value, active)?,
            }),
            shnex::FIND_FIRST => Ok(Expr::FindFirst {
                nodes: with_nodes(false, active)?,
                shape: self.shape(key, value)?,
            }),
            shnex::MATCH_ALL => Ok(Expr::MatchAll {
                nodes: with_nodes(false, active)?,
                shape: self.shape(key, value)?,
            }),
            shnex::NODES_MATCHING => {
                call.only(&[key])?;
                Ok(Expr::NodesMatching(self.shape(key, value)?))
            }
            other => Err(ill(format!("{} is not a function", name(other)))),
        }
    }

    /// A call of a built-in list parameter function: the node has exactly one
    /// triple, whose object holds the arguments.
    fn list_function(
        &self,
        call: &Call<'_>,
        key: &str,
        active: &mut Vec<Term>,
    ) -> Result<Expr, Problem> {
        call.only(&[key])?;
        let arguments = self.arguments(call.required(key, key)?, active)?;
        if key == shnex::CONFORMS_TO_SHAPE {
            let Ok([node, shape]) = <[Expr; 2]>::try_from(arguments) else {
                return Err(ill(
                    "shnex:conformsToShape takes two arguments: a node and a shape",
                ));
            };
            return Ok(Expr::ConformsToShape(Box::new(node), Box::new(shape)));
        }
        if !sparql::AVAILABLE {
            return Err(Problem::Unsupported(format!(
                "{} needs SPARQL: {NO_SPARQL}",
                name(key)
            )));
        }
        let local_name = key.strip_prefix(sparql_ns::NS).unwrap_or(key);
        let function = SparqlFunction::new(local_name, arguments.len()).map_err(ill)?;
        Ok(Expr::Sparql(Box::new(function), arguments))
    }

    /// A call of a function declared in the shapes graph.
    fn custom(
        &self,
        call: &Call<'_>,
        function: FunctionId,
        key: &str,
        list: bool,
        active: &mut Vec<Term>,
    ) -> Result<Expr, Problem> {
        if list {
            call.only(&[key])?;
            let arguments = self.arguments(call.required(key, key)?, active)?;
            return Ok(Expr::CallList {
                function,
                arguments,
            });
        }
        let parameters = self
            .functions
            .parameters
            .get(&function)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let allowed: Vec<&str> = std::iter::once(key)
            .chain(parameters.iter().map(NamedNode::as_str))
            .collect();
        call.only(&allowed)?;
        let mut arguments = Vec::new();
        for parameter in parameters {
            if let Some(value) = call.one(parameter.as_str())? {
                arguments.push((parameter.clone(), self.expr(value, active)?));
            }
        }
        Ok(Expr::CallNamed {
            function,
            arguments,
        })
    }
}

impl Builder<'_> {
    /// A node expression that is the value of `predicate`. A problem with it
    /// is recorded on the shape.
    pub(super) fn expression(&mut self, predicate: &str, value: &Term) -> Option<Expr> {
        match self.context.expressions().compile(value) {
            Ok(expr) => Some(expr),
            Err(Problem::IllFormed(message)) => {
                self.ill(format!("{}: {message}", local(predicate)));
                None
            }
            Err(Problem::Unsupported(message)) => {
                self.unsupported
                    .get_or_insert_with(|| format!("{}: {message}", local(predicate)));
                None
            }
        }
    }

    /// `sh:expression` and `sh:nodeByExpression`: one constraint per value.
    pub(super) fn expression_constraints(&mut self) {
        let graph = self.context.graph;
        for value in sorted(self.all(sh::EXPRESSION)) {
            if let Some(expr) = self.expression(sh::EXPRESSION, &value) {
                let constraint = ExpressionConstraint {
                    copy: deep_copy(graph, &value),
                    node: value.clone(),
                    expr,
                };
                self.push(
                    sh::EXPRESSION_CC,
                    ConstraintKind::Expression(Box::new(constraint)),
                    &[(sh::EXPRESSION, &value)],
                );
            }
        }
        for value in sorted(self.all(sh::NODE_BY_EXPRESSION)) {
            if let Some(expr) = self.expression(sh::NODE_BY_EXPRESSION, &value) {
                self.push(
                    sh::NODE_BY_EXPRESSION_CC,
                    ConstraintKind::NodeByExpression(Box::new(expr)),
                    &[(sh::NODE_BY_EXPRESSION, &value)],
                );
            }
        }
    }
}
