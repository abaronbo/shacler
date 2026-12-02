//! Compiling the SHACL-SPARQL parts of a shapes graph: prefix declarations,
//! `sh:sparql` constraints, SPARQL-based constraint components and the two
//! query-based node expressions.

use std::collections::{BTreeMap, HashSet};

use super::{Builder, Meta, is_node, local, subclasses};
use crate::ir::{ComponentConstraint, Constraint, ConstraintKind, Expr, SparqlConstraint};
use crate::literal;
use crate::rdf::{Graph, Literal, NamedNode, Term, named};
use crate::sparql::{self, Form, Query, QueryError};
use crate::vocab::{owl, rdf, sh, xsd};

/// Names a parameter cannot have, because the validators use them.
const RESERVED_NAMES: [&str; 6] = ["this", "path", "PATH", "value", "message", "failure"];

const NO_SPARQL: &str = "this build of shacl-rs has no SPARQL support (cargo feature `sparql`)";

/// Terms in a stable order, so nothing depends on index internals.
fn sorted(mut terms: Vec<Term>) -> Vec<Term> {
    terms.sort_by_cached_key(|t| (t.is_blank_node(), t.to_string()));
    terms
}

/// The text of a query: a literal of datatype `xsd:string`.
fn query_text(term: &Term) -> Option<&str> {
    match term {
        Term::Literal(literal) if literal.datatype().as_str() == xsd::STRING => {
            Some(literal.value())
        }
        _ => None,
    }
}

fn literals(graph: &Graph, node: &Term, predicate: &str) -> Vec<Literal> {
    sorted(graph.objects(node, predicate))
        .into_iter()
        .filter_map(|value| match value {
            Term::Literal(literal) => Some(literal),
            _ => None,
        })
        .collect()
}

/// The prefix declarations of a shapes graph.
pub(super) struct Prefixes<'a> {
    graph: &'a Graph,
    /// The declarations that apply to a query without `sh:prefixes`.
    fallback: Result<Vec<(String, String)>, String>,
}

impl<'a> Prefixes<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        // Without sh:prefixes, a query gets the declarations made at the
        // graph's ontology or shapes-graph nodes.
        let classes = subclasses(
            graph,
            &[
                owl::ONTOLOGY,
                sh::DATA_GRAPH,
                sh::SHAPES_GRAPH,
                sh::RULES_GRAPH,
            ],
        );
        let mut owners = HashSet::new();
        for class in &classes {
            owners.extend(graph.subjects(rdf::TYPE, class));
        }
        Self {
            graph,
            fallback: declarations(graph, owners),
        }
    }

    /// The (prefix, namespace) pairs for the query at `node`.
    pub fn of(&self, node: &Term) -> Result<Vec<(String, String)>, QueryError> {
        let roots = self.graph.objects(node, sh::PREFIXES);
        if roots.is_empty() {
            return self.fallback.clone().map_err(QueryError::invalid);
        }
        // sh:prefixes/(^owl:versionIRI)?/(owl:imports/(^owl:versionIRI)?)*/sh:declare
        let mut owners = HashSet::new();
        let mut queue = roots;
        while let Some(owner) = queue.pop() {
            if owners.insert(owner.clone()) {
                queue.extend(self.graph.subjects(owl::VERSION_IRI, &owner));
                queue.extend(self.graph.objects(&owner, owl::IMPORTS));
            }
        }
        declarations(self.graph, owners).map_err(QueryError::invalid)
    }

    /// Parses the query at `node` with the prefixes that apply to it.
    fn parse(
        &self,
        node: &Term,
        text: &str,
        form: Form,
        prebound: &[&str],
    ) -> Result<Query, QueryError> {
        Query::parse(text, &self.of(node)?, form, prebound)
    }
}

/// Puts what the query belongs to in front of an error's message.
fn located(error: QueryError, place: impl std::fmt::Display) -> QueryError {
    QueryError {
        message: format!("{place}: {}", error.message),
        ..error
    }
}

/// The prefix declarations at the given nodes.
fn declarations(graph: &Graph, owners: HashSet<Term>) -> Result<Vec<(String, String)>, String> {
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    for owner in &owners {
        for declaration in graph.objects(owner, sh::DECLARE) {
            let prefix = graph.objects(&declaration, sh::PREFIX);
            let namespace = graph.objects(&declaration, sh::NAMESPACE);
            let ([Term::Literal(prefix)], [Term::Literal(namespace)]) =
                (prefix.as_slice(), namespace.as_slice())
            else {
                return Err(format!(
                    "prefix declaration {declaration} needs exactly one sh:prefix and one sh:namespace, both literals"
                ));
            };
            match found.get(prefix.value()) {
                Some(existing) if existing != namespace.value() => {
                    return Err(format!(
                        "prefix \"{}\" is declared with two namespaces, <{existing}> and <{}>",
                        prefix.value(),
                        namespace.value()
                    ));
                }
                _ => {
                    found.insert(prefix.value().to_owned(), namespace.value().to_owned());
                }
            }
        }
    }
    Ok(found.into_iter().collect())
}

/// A parameter of a constraint component.
pub(super) struct Parameter {
    /// The property a shape uses to give the parameter a value.
    pub path: NamedNode,
    /// The variable the value is pre-bound to.
    pub name: String,
    pub optional: bool,
}

/// A validator of a constraint component.
pub(super) struct Validator {
    query: Query,
    ask: bool,
    messages: Vec<Literal>,
}

/// A SPARQL-based constraint component declared in the shapes graph.
pub(super) struct Component {
    pub node: NamedNode,
    pub parameters: Vec<Parameter>,
    messages: Vec<Literal>,
    validator: Option<Result<Validator, QueryError>>,
    node_validator: Option<Result<Validator, QueryError>>,
    property_validator: Option<Result<Validator, QueryError>>,
    /// Set if the declaration breaks a syntax rule.
    problem: Option<String>,
}

/// The local name of an IRI: the longest NCName at its end, not counting a
/// start directly after the IRI's first colon.
fn local_name(iri: &str) -> &str {
    let is_name_char = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    let is_start_char = |c: char| c.is_alphabetic() || c == '_';
    let mut start = iri.len();
    for (index, c) in iri.char_indices().rev() {
        if !is_name_char(c) {
            break;
        }
        start = index;
    }
    if start > 0 && iri.find(':') == Some(start - 1) {
        start += iri[start..].chars().next().map_or(0, char::len_utf8);
    }
    iri[start..].trim_start_matches(|c| !is_start_char(c))
}

/// The constraint components declared in a shapes graph, in a stable order.
///
/// Components in the SHACL namespace are left out: they describe the
/// built-in components, which the engine validates natively.
pub(super) fn components(graph: &Graph, prefixes: &Prefixes<'_>) -> Vec<Component> {
    let mut nodes = HashSet::new();
    for class in &subclasses(graph, &[sh::CONSTRAINT_COMPONENT]) {
        nodes.extend(graph.subjects(rdf::TYPE, class));
    }
    sorted(nodes.into_iter().collect())
        .into_iter()
        .filter_map(|node| match node {
            Term::NamedNode(iri) if !iri.as_str().starts_with(sh::NS) => Some(iri),
            _ => None,
        })
        .map(|iri| component(graph, prefixes, iri))
        .collect()
}

fn component(graph: &Graph, prefixes: &Prefixes<'_>, iri: NamedNode) -> Component {
    let node = Term::NamedNode(iri.clone());
    let mut problem: Option<String> = None;
    let mut ill = |message: String| {
        problem.get_or_insert(message);
    };

    let mut parameters: Vec<Parameter> = Vec::new();
    for declaration in sorted(graph.objects(&node, sh::PARAMETER)) {
        let paths = graph.objects(&declaration, sh::PATH);
        let [Term::NamedNode(path)] = paths.as_slice() else {
            ill(format!(
                "parameter declaration {declaration} needs exactly one sh:path, an IRI"
            ));
            continue;
        };
        let name = local_name(path.as_str()).to_owned();
        if !sparql::is_variable_name(&name) {
            ill(format!(
                "the local name of parameter {path} is not a SPARQL variable name"
            ));
        } else if RESERVED_NAMES.contains(&name.as_str()) {
            ill(format!("a parameter cannot be named \"{name}\" ({path})"));
        } else if parameters.iter().any(|p| p.name == name) {
            ill(format!("two parameters are named \"{name}\""));
        }
        let optional = match graph.objects(&declaration, sh::OPTIONAL).as_slice() {
            [] => false,
            [value] if literal::boolean_value(value).is_some() => literal::is_true(value),
            _ => {
                ill(format!(
                    "sh:optional of parameter {path} must be one boolean"
                ));
                false
            }
        };
        parameters.push(Parameter {
            path: path.clone(),
            name,
            optional,
        });
    }
    parameters.sort_by(|a, b| a.path.as_str().cmp(b.path.as_str()));
    if !parameters.iter().any(|p| !p.optional) {
        ill("a constraint component needs at least one parameter that is not optional".to_owned());
    }

    let names: Vec<&str> = parameters.iter().map(|p| p.name.as_str()).collect();
    let slot = |predicate: &str| {
        sorted(graph.objects(&node, predicate))
            .first()
            .map(|value| validator(graph, prefixes, value, &names))
    };
    Component {
        messages: literals(graph, &node, sh::MESSAGE),
        validator: slot(sh::VALIDATOR),
        node_validator: slot(sh::NODE_VALIDATOR),
        property_validator: slot(sh::PROPERTY_VALIDATOR),
        node: iri,
        parameters,
        problem,
    }
}

fn validator(
    graph: &Graph,
    prefixes: &Prefixes<'_>,
    node: &Term,
    parameters: &[&str],
) -> Result<Validator, QueryError> {
    let asks = graph.objects(node, sh::ASK);
    let selects = graph.objects(node, sh::SELECT);
    let (text, form, property) = match (asks.as_slice(), selects.as_slice()) {
        ([ask], []) => (ask, Form::Ask, "sh:ask"),
        ([], [select]) => (select, Form::Select, "sh:select"),
        _ => {
            return Err(QueryError::invalid(format!(
                "validator {node} needs exactly one of sh:ask and sh:select"
            )));
        }
    };
    let place = format!("{property} of validator {node}");
    let text =
        query_text(text).ok_or_else(|| QueryError::invalid(format!("{place} must be a string")))?;
    let mut prebound = vec!["this"];
    if form == Form::Ask {
        prebound.push("value");
    }
    prebound.extend(parameters);
    let query = prefixes
        .parse(node, text, form, &prebound)
        .map_err(|e| located(e, &place))?;
    if form == Form::Select && !query.projects("this") {
        return Err(QueryError::invalid(format!(
            "{place} must have $this in its SELECT clause"
        )));
    }
    Ok(Validator {
        query,
        ask: form == Form::Ask,
        messages: literals(graph, node, sh::MESSAGE),
    })
}

impl Builder<'_> {
    fn no_sparql(&mut self) {
        self.unsupported.get_or_insert_with(|| NO_SPARQL.to_owned());
    }

    /// Records that a query cannot be used: the shape is ill-formed, or
    /// unsupported if the query only needs something that is not implemented.
    fn reject(&mut self, error: &QueryError) {
        if error.unsupported {
            self.unsupported
                .get_or_insert_with(|| error.message.clone());
        } else {
            self.ill(error.message.clone());
        }
    }

    /// `sh:severity`, `sh:message` and `sh:deactivated` stated on a
    /// constraint's own node.
    fn node_meta(&mut self, node: &Term) -> Meta {
        let graph = self.context.graph;
        let mut meta = Meta::default();
        match graph.objects(node, sh::SEVERITY).as_slice() {
            [] => {}
            [severity] => meta.severity = self.iri(sh::SEVERITY, severity),
            _ => self.ill(format!("more than one sh:severity on {node}")),
        }
        for message in sorted(graph.objects(node, sh::MESSAGE)) {
            match message {
                Term::Literal(literal) => meta.messages.push(literal),
                other => self.ill(format!("sh:message must be a literal, got {other}")),
            }
        }
        match graph.objects(node, sh::DEACTIVATED).as_slice() {
            [] => {}
            [deactivated] => meta.deactivated = self.expression(sh::DEACTIVATED, deactivated),
            _ => self.ill(format!("more than one sh:deactivated on {node}")),
        }
        meta
    }

    /// `sh:sparql`: one constraint per value.
    pub(super) fn sparql_constraints(&mut self) {
        let values = sorted(self.all(sh::SPARQL));
        if values.is_empty() {
            return;
        }
        if !sparql::AVAILABLE {
            return self.no_sparql();
        }
        let context = self.context;
        for value in values {
            if !is_node(&value) {
                self.ill(format!(
                    "sh:sparql must be an IRI or a blank node, got {value}"
                ));
                continue;
            }
            let selects = context.graph.objects(&value, sh::SELECT);
            let text = match selects.as_slice() {
                [select] => query_text(select),
                _ => None,
            };
            let Some(text) = text else {
                self.ill(format!(
                    "SPARQL constraint {value} needs exactly one sh:select, a string"
                ));
                continue;
            };
            let parsed = context
                .prefixes
                .parse(&value, text, Form::Select, &["this"]);
            let query = match parsed {
                Ok(query) => query,
                Err(e) => {
                    let place = format!("sh:select of SPARQL constraint {value}");
                    self.reject(&located(e, place));
                    continue;
                }
            };
            if !query.projects("this") {
                self.ill(format!(
                    "sh:select of SPARQL constraint {value} must have $this in its SELECT clause"
                ));
                continue;
            }
            let query = match &self.path {
                Some(path) => query.with_path(path),
                None => query,
            };
            // Settings on the constraint itself come first, then the ones on
            // reifiers of the sh:sparql triple.
            let own = self.node_meta(&value);
            let reified = self.meta(&[(sh::SPARQL, &value)]);
            self.constraints.push(Constraint {
                component: named(sh::SPARQL_CC),
                kind: ConstraintKind::Sparql(Box::new(SparqlConstraint {
                    node: value.clone(),
                    query,
                })),
                severity: own.severity.or(reified.severity),
                messages: if own.messages.is_empty() {
                    reified.messages
                } else {
                    own.messages
                },
                deactivated: own.deactivated.or(reified.deactivated),
            });
        }
    }

    /// Constraints of the SPARQL-based constraint components whose parameters
    /// the shape uses.
    pub(super) fn component_constraints(&mut self, is_property_shape: bool) {
        let context = self.context;
        for component in context.components {
            let values: Vec<Vec<Term>> = component
                .parameters
                .iter()
                .map(|p| sorted(self.all(p.path.as_str())))
                .collect();
            if values.iter().all(Vec::is_empty) {
                continue;
            }
            if !sparql::AVAILABLE {
                return self.no_sparql();
            }
            if let Some(problem) = &component.problem {
                self.ill(format!(
                    "constraint component {}: {problem}",
                    component.node
                ));
                continue;
            }
            // Without a value for every mandatory parameter there is no constraint.
            let complete = component
                .parameters
                .iter()
                .zip(&values)
                .all(|(parameter, values)| parameter.optional || !values.is_empty());
            if !complete {
                continue;
            }
            // Without a validator for this kind of shape the constraint is ignored.
            let specific = if is_property_shape {
                &component.property_validator
            } else {
                &component.node_validator
            };
            let validator = match specific.as_ref().or(component.validator.as_ref()) {
                None => continue,
                Some(Ok(validator)) => validator,
                Some(Err(e)) => {
                    let place = format!("constraint component {}", component.node);
                    self.reject(&located(e.clone(), place));
                    continue;
                }
            };
            // A component with one parameter gives a constraint per value;
            // otherwise each parameter has at most one value.
            let sets: Vec<Vec<(usize, Term)>> = if let [only] = values.as_slice() {
                only.iter().map(|value| vec![(0, value.clone())]).collect()
            } else {
                let repeated = component
                    .parameters
                    .iter()
                    .zip(&values)
                    .find(|(_, values)| values.len() > 1);
                if let Some((parameter, _)) = repeated {
                    self.ill(format!(
                        "more than one value for {}, a parameter of constraint component {}",
                        local(parameter.path.as_str()),
                        component.node
                    ));
                    continue;
                }
                vec![
                    values
                        .iter()
                        .enumerate()
                        .filter_map(|(index, values)| Some((index, values.first()?.clone())))
                        .collect(),
                ]
            };
            for set in sets {
                let triples: Vec<(&str, &Term)> = set
                    .iter()
                    .map(|(index, value)| (component.parameters[*index].path.as_str(), value))
                    .collect();
                let reified = self.meta(&triples);
                let query = match &self.path {
                    Some(path) if !validator.ask => validator.query.with_path(path),
                    _ => validator.query.clone(),
                };
                let messages = [&validator.messages, &component.messages, &reified.messages]
                    .into_iter()
                    .find(|messages| !messages.is_empty())
                    .cloned()
                    .unwrap_or_default();
                let parameters = set
                    .iter()
                    .map(|(index, value)| {
                        (component.parameters[*index].name.clone(), value.clone())
                    })
                    .collect();
                self.constraints.push(Constraint {
                    component: component.node.clone(),
                    kind: ConstraintKind::Component(Box::new(ComponentConstraint {
                        parameters,
                        query,
                        ask: validator.ask,
                    })),
                    severity: reified.severity,
                    messages,
                    deactivated: reified.deactivated,
                });
            }
        }
    }

    /// True if the node is a select expression or a SPARQL expr expression.
    pub(super) fn is_query_expression(&self, node: &Term) -> bool {
        let graph = self.context.graph;
        graph.object(node, sh::SELECT).is_some() || graph.object(node, sh::SPARQL_EXPR).is_some()
    }

    /// `[ sh:select "..." ]` or `[ sh:sparqlExpr "..." ]` as a node expression.
    pub(super) fn query_expression(&mut self, predicate: &str, node: &Term) -> Option<Expr> {
        if !sparql::AVAILABLE {
            self.no_sparql();
            return None;
        }
        let context = self.context;
        let selects = context.graph.objects(node, sh::SELECT);
        let exprs = context.graph.objects(node, sh::SPARQL_EXPR);
        let text = match (selects.as_slice(), exprs.as_slice()) {
            ([select], []) => query_text(select).map(str::to_owned),
            ([], [expr]) => query_text(expr).map(|e| format!("SELECT ({e} AS ?result) WHERE {{}}")),
            _ => None,
        };
        let Some(text) = text else {
            self.ill(format!(
                "{}: a SPARQL node expression needs exactly one sh:select or sh:sparqlExpr, a string",
                local(predicate)
            ));
            return None;
        };
        let parsed = context.prefixes.parse(node, &text, Form::Select, &["this"]);
        match parsed {
            Ok(query) if query.projected().len() == 1 => Some(Expr::Select(Box::new(query))),
            Ok(_) => {
                self.ill(format!(
                    "{}: the query of a select expression must have exactly one variable in its SELECT clause",
                    local(predicate)
                ));
                None
            }
            Err(e) => {
                self.reject(&located(e, local(predicate)));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::local_name;

    #[test]
    fn local_names() {
        assert_eq!(local_name("http://example.com/ns#lang"), "lang");
        assert_eq!(
            local_name("http://example.com/ns/maxURILength"),
            "maxURILength"
        );
        assert_eq!(local_name("http://example.com/ns#9lives"), "lives");
        assert_eq!(local_name("urn:name"), "ame");
        assert_eq!(local_name("http://example.com/"), "");
    }
}
