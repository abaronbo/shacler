//! Compiling the inference rules of a shapes graph: triple rules, SPARQL
//! rules, the rules of SPARQL rule templates, and rule sets.
//!
//! As with shapes, a rule that breaks a syntax rule does not abort
//! compilation: the problem is recorded on the rule and becomes a failure
//! when the rule is to be executed.

use std::collections::{HashMap, HashSet};

use super::sparql::{NO_SPARQL, Parameter, located, parameters, query_text, sorted};
use super::{Context, local, subclasses};
use crate::ir::{Expr, Problem, Rule, RuleId, RuleKind, RuleProblem, RuleSet};
use crate::literal;
use crate::rdf::{Graph, Literal, Term, TermSet, named};
use crate::sparql::{self, Form, Query, QueryError};
use crate::vocab::{rdf, sh, xsd};

/// The classes whose instances are rules whatever else the graph says.
const RULE_CLASSES: [&str; 3] = [sh::RULE_CLASS, sh::SPARQL_RULE, sh::TRIPLE_RULE];

/// The name a rule template cannot give a parameter: the focus node has it.
const RESERVED_NAMES: [&str; 1] = ["this"];

fn ill(message: impl Into<String>) -> RuleProblem {
    RuleProblem::Shapes(Problem::IllFormed(message.into()))
}

fn query_problem(error: QueryError) -> RuleProblem {
    RuleProblem::Shapes(if error.unsupported {
        Problem::Unsupported(error.message)
    } else {
        Problem::IllFormed(error.message)
    })
}

/// The SHACL instances of the given classes.
fn instances(graph: &Graph, classes: &HashSet<Term>) -> TermSet {
    let mut nodes = TermSet::new();
    for class in classes {
        nodes.extend(graph.subjects(rdf::TYPE, class));
    }
    nodes
}

/// The SPARQL rule templates of a graph: the IRIs that are instances of
/// `sh:SPARQLRuleTemplate`.
fn template_nodes(graph: &Graph) -> Vec<Term> {
    let classes = subclasses(graph, &[sh::SPARQL_RULE_TEMPLATE]);
    sorted(
        instances(graph, &classes)
            .into_iter()
            .filter(Term::is_named_node)
            .collect(),
    )
}

/// The rules of a shapes graph, in a stable order: the values of `sh:rule`
/// and `sh:hasRule`, and the instances of `sh:Rule`, of the built-in rule
/// types and of the rule templates.
pub(super) fn rule_nodes(graph: &Graph) -> Vec<Term> {
    let mut nodes = TermSet::new();
    for predicate in [sh::RULE, sh::HAS_RULE] {
        nodes.extend(
            graph
                .with_predicate(predicate)
                .into_iter()
                .map(|(_, rule)| rule)
                .filter(|rule| !rule.is_literal()),
        );
    }
    let mut classes = subclasses(graph, &RULE_CLASSES);
    for template in template_nodes(graph) {
        classes.extend(subclasses(graph, &[template_iri(&template)]));
    }
    nodes.extend(instances(graph, &classes));
    sorted(nodes.into_iter().collect())
}

fn template_iri(template: &Term) -> &str {
    match template {
        Term::NamedNode(iri) => iri.as_str(),
        _ => "",
    }
}

/// A SPARQL rule template: a rule type that the shapes graph declares.
struct Template {
    node: Term,
    /// The template and its subclasses: a rule with one of these as its type
    /// is a rule of the template.
    classes: HashSet<Term>,
    parameters: Vec<Parameter>,
    /// Set if the declaration breaks a syntax rule.
    problem: Option<String>,
}

/// The values of a rule's properties, and the first syntax problem met
/// while reading them.
struct Reader<'a> {
    graph: &'a Graph,
    node: &'a Term,
    problem: Option<String>,
}

impl Reader<'_> {
    fn ill(&mut self, message: impl Into<String>) {
        self.problem.get_or_insert_with(|| message.into());
    }

    fn all(&self, predicate: &str) -> Vec<Term> {
        sorted(self.graph.objects(self.node, predicate))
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

    /// `sh:deactivated` or `sh:runOnce`: one of the two boolean literals.
    fn flag(&mut self, predicate: &str) -> bool {
        match self.one(predicate) {
            None => false,
            Some(value) if literal::is_true(&value) => true,
            Some(value) if literal::is_false(&value) => false,
            Some(other) => {
                self.ill(format!(
                    "{} must be true or false, got {other}",
                    local(predicate)
                ));
                false
            }
        }
    }

    /// `sh:layer` or `sh:order`: an integer or decimal, 0 by default.
    fn number(&mut self, predicate: &str) -> Term {
        let zero = || Term::Literal(Literal::new_typed_literal("0", named(xsd::INTEGER)));
        match self.one(predicate) {
            None => zero(),
            Some(Term::Literal(number))
                if matches!(number.datatype().as_str(), xsd::INTEGER | xsd::DECIMAL)
                    && !literal::is_ill_typed(&number) =>
            {
                Term::Literal(number)
            }
            Some(other) => {
                self.ill(format!(
                    "{} must be an xsd:integer or xsd:decimal, got {other}",
                    local(predicate)
                ));
                zero()
            }
        }
    }
}

struct RuleCompiler<'a> {
    context: &'a Context<'a>,
    sparql_rule_types: HashSet<Term>,
    triple_rule_types: HashSet<Term>,
    templates: Vec<Template>,
}

/// Compiles the rules at `nodes` and the rule sets of the graph.
pub(super) fn compile(
    context: &Context<'_>,
    nodes: &[Term],
) -> (Vec<Rule>, HashMap<Term, RuleSet>) {
    let graph = context.graph;
    let templates = template_nodes(graph)
        .into_iter()
        .map(|node| {
            let mut problem: Option<String> = None;
            let parameters = parameters(graph, &node, &RESERVED_NAMES, &mut |message| {
                problem.get_or_insert(message);
            });
            Template {
                classes: subclasses(graph, &[template_iri(&node)]),
                node,
                parameters,
                problem,
            }
        })
        .collect();
    let compiler = RuleCompiler {
        context,
        sparql_rule_types: subclasses(graph, &[sh::SPARQL_RULE]),
        triple_rule_types: subclasses(graph, &[sh::TRIPLE_RULE]),
        templates,
    };
    let rules: Vec<Rule> = nodes.iter().map(|node| compiler.rule(node)).collect();
    let index: HashMap<&Term, RuleId> = nodes.iter().enumerate().map(|(i, n)| (n, i)).collect();
    (rules, rule_sets(graph, &index))
}

/// The rule sets of a graph: the instances of `sh:RuleSet`.
fn rule_sets(graph: &Graph, rules: &HashMap<&Term, RuleId>) -> HashMap<Term, RuleSet> {
    let classes = subclasses(graph, &[sh::RULE_SET]);
    let nodes = instances(graph, &classes);
    let mut sets = HashMap::new();
    for node in &nodes {
        let mut set = RuleSet::default();
        let mut ill = |message: String| {
            set.problem.get_or_insert(message);
        };
        if !node.is_named_node() {
            ill("a rule set must be an IRI".to_owned());
        }
        for rule in sorted(graph.objects(node, sh::HAS_RULE)) {
            match rules.get(&rule) {
                Some(id) => set.rules.push(*id),
                None => ill(format!("sh:hasRule must be a rule, got {rule}")),
            }
        }
        for included in sorted(graph.objects(node, sh::INCLUDES_RULE_SET)) {
            if nodes.contains(&included) && included.is_named_node() {
                set.includes.push(included);
            } else {
                ill(format!(
                    "sh:includesRuleSet must be the IRI of a rule set, got {included}"
                ));
            }
        }
        set.processor = sorted(graph.objects(node, sh::RULE_PROCESSOR))
            .into_iter()
            .next();
        sets.insert(node.clone(), set);
    }
    sets
}

impl RuleCompiler<'_> {
    fn rule(&self, node: &Term) -> Rule {
        let context = self.context;
        let graph = context.graph;
        let mut reader = Reader {
            graph,
            node,
            problem: None,
        };

        // The shapes that link to the rule. A link from a node that is not
        // compiled as a shape still makes the rule a shape rule.
        let subjects = sorted(graph.subjects(sh::RULE, node));
        let shape_rule = !subjects.is_empty();
        let shapes = subjects
            .iter()
            .filter_map(|shape| context.by_node.get(shape).copied())
            .collect();

        let deactivated = reader.flag(sh::DEACTIVATED);
        let layer = reader.number(sh::LAYER);
        let order = reader.number(sh::ORDER);
        let run_once = reader.flag(sh::RUN_ONCE);
        let mut expected = Vec::new();
        for value in reader.all(sh::EXPECTED_PREDICATE) {
            match value {
                Term::NamedNode(predicate) => expected.push(predicate),
                other => reader.ill(format!("sh:expectedPredicate must be an IRI, got {other}")),
            }
        }
        let conditions = context.conditions(&reader.all(sh::CONDITION), &mut |message| {
            reader.problem.get_or_insert(message);
        });
        let processor = reader.all(sh::RULE_PROCESSOR).into_iter().next();

        let kind = match reader.problem.take() {
            Some(problem) => Err(ill(problem)),
            None => self.kind(node, shape_rule),
        };
        Rule {
            node: node.clone(),
            shapes,
            shape_rule,
            conditions,
            deactivated,
            layer,
            order,
            run_once,
            expected,
            processor,
            kind: kind.map_err(|problem| at_rule(problem, node)),
        }
    }

    /// The execution instructions of the first rule type of the rule that
    /// this engine can execute.
    fn kind(&self, node: &Term, shape_rule: bool) -> Result<RuleKind, RuleProblem> {
        let types = self.context.graph.types(node);
        let has = |classes: &HashSet<Term>| types.iter().any(|t| classes.contains(t));
        let mut first_problem = None;
        let mut attempt = |result: Result<RuleKind, RuleProblem>| match result {
            Ok(kind) => Some(kind),
            Err(problem) => {
                first_problem.get_or_insert(problem);
                None
            }
        };
        if has(&self.sparql_rule_types) {
            if let Some(kind) = attempt(self.sparql_rule(node, shape_rule)) {
                return Ok(kind);
            }
        }
        for template in &self.templates {
            if has(&template.classes) {
                if let Some(kind) = attempt(self.template_rule(node, template, shape_rule)) {
                    return Ok(kind);
                }
            }
        }
        if has(&self.triple_rule_types) {
            if let Some(kind) = attempt(self.triple_rule(node)) {
                return Ok(kind);
            }
        }
        Err(first_problem.unwrap_or_else(|| {
            RuleProblem::Rule("none of its rule types is one this engine can execute".to_owned())
        }))
    }

    /// Parses the `sh:construct` of `owner`, a rule or a rule template.
    fn construct(&self, owner: &Term, prebound: &[&str]) -> Result<Query, RuleProblem> {
        if !sparql::AVAILABLE {
            return Err(RuleProblem::Shapes(Problem::Unsupported(
                NO_SPARQL.to_owned(),
            )));
        }
        let values = self.context.graph.objects(owner, sh::CONSTRUCT);
        let text = match values.as_slice() {
            [only] => query_text(only),
            _ => None,
        };
        let Some(text) = text else {
            return Err(ill(format!(
                "{owner} needs exactly one sh:construct, a string"
            )));
        };
        self.context
            .prefixes
            .parse(owner, text, Form::Construct, prebound)
            .map_err(|e| query_problem(located(e, format!("sh:construct of {owner}"))))
    }

    /// `sh:SPARQLRule`
    fn sparql_rule(&self, node: &Term, shape_rule: bool) -> Result<RuleKind, RuleProblem> {
        let prebound: &[&str] = if shape_rule { &["this"] } else { &[] };
        Ok(RuleKind::Construct {
            query: Box::new(self.construct(node, prebound)?),
            parameters: Vec::new(),
        })
    }

    /// A rule of a SPARQL rule template: the query of the template, with the
    /// values the rule has for its parameters.
    fn template_rule(
        &self,
        node: &Term,
        template: &Template,
        shape_rule: bool,
    ) -> Result<RuleKind, RuleProblem> {
        if let Some(problem) = &template.problem {
            return Err(ill(format!("rule template {}: {problem}", template.node)));
        }
        let graph = self.context.graph;
        let mut values = Vec::new();
        for parameter in &template.parameters {
            let found = sorted(graph.objects(node, parameter.path.as_str()));
            match found.as_slice() {
                [] if parameter.optional => {}
                [] => {
                    return Err(RuleProblem::Rule(format!(
                        "it has no value for {}, a parameter of its rule template {}",
                        parameter.path, template.node
                    )));
                }
                [value] => values.push((parameter.name.clone(), value.clone())),
                _ => {
                    return Err(ill(format!(
                        "more than one value for {}, a parameter of rule template {}",
                        parameter.path, template.node
                    )));
                }
            }
        }
        let mut prebound: Vec<&str> = if shape_rule { vec!["this"] } else { Vec::new() };
        prebound.extend(template.parameters.iter().map(|p| p.name.as_str()));
        Ok(RuleKind::Construct {
            query: Box::new(self.construct(&template.node, &prebound)?),
            parameters: values,
        })
    }

    /// `sh:TripleRule`
    fn triple_rule(&self, node: &Term) -> Result<RuleKind, RuleProblem> {
        let graph = self.context.graph;
        let part = |predicate: &str| -> Result<Option<Expr>, RuleProblem> {
            let values = graph.objects(node, predicate);
            let value = match values.as_slice() {
                [] => return Ok(None),
                [only] => only,
                _ => {
                    return Err(ill(format!("more than one value for {}", local(predicate))));
                }
            };
            let place = |message: String| format!("{}: {message}", local(predicate));
            match self.context.expressions().compile(value) {
                Ok(expr) => Ok(Some(expr)),
                Err(Problem::IllFormed(m)) => Err(ill(place(m))),
                Err(Problem::Unsupported(m)) => {
                    Err(RuleProblem::Shapes(Problem::Unsupported(place(m))))
                }
            }
        };
        Ok(RuleKind::Triple {
            subject: part(sh::SUBJECT)?,
            predicate: part(sh::PREDICATE)?,
            object: part(sh::OBJECT)?,
        })
    }
}

/// Puts the rule in front of a problem's message.
fn at_rule(problem: RuleProblem, node: &Term) -> RuleProblem {
    let place = |message: String| format!("rule {node}: {message}");
    match problem {
        RuleProblem::Shapes(Problem::IllFormed(m)) => {
            RuleProblem::Shapes(Problem::IllFormed(place(m)))
        }
        RuleProblem::Shapes(Problem::Unsupported(m)) => {
            RuleProblem::Shapes(Problem::Unsupported(place(m)))
        }
        RuleProblem::Rule(m) => RuleProblem::Rule(place(m)),
    }
}
