//! Executing the inference rules of a shapes graph.
//!
//! The data graph is the base graph and is never changed. The triples that
//! rules produce make up the inference graph, and rules read the evaluation
//! graph: the base graph together with the inference graph. The evaluation
//! graph only changes between the executions of groups of rules, so a run
//! over it lives for one such group.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::Arc;

use super::expr::Scope;
use super::{Check, Run, fail, problem_failure};
use crate::Options;
use crate::error::{Failure, FailureKind};
use crate::ir::{Compiled, Expr, Rule, RuleId, RuleKind, RuleProblem};
use crate::literal;
use crate::path::Path;
use crate::rdf::{Graph, NamedNode, NamedOrBlankNode, Term, TermSet, Triple, is_iri, named};
use crate::sparql::RuleScope;
use crate::vocab::{rdf, sh};

/// What executing a rule set gives.
pub(crate) struct Inferred {
    /// The inference graph: the inferred triples, none of which is in the
    /// base graph.
    pub inferred: Graph,
    /// The base graph together with the inferred triples.
    pub evaluation: Graph,
}

fn rule_failure(message: impl Into<String>) -> Failure {
    fail(FailureKind::Rule, message)
}

/// The failure that says why a rule cannot be executed.
fn kind_failure(problem: &RuleProblem) -> Failure {
    match problem {
        RuleProblem::Shapes(problem) => problem_failure(problem),
        RuleProblem::Rule(message) => rule_failure(message.clone()),
    }
}

/// The numeric order of two values of `sh:layer` or `sh:order`.
fn numeric(a: &Term, b: &Term) -> Ordering {
    literal::compare(a, b).unwrap_or(Ordering::Equal)
}

fn as_subject(term: &Term) -> Option<NamedOrBlankNode> {
    match term {
        Term::NamedNode(iri) => Some(NamedOrBlankNode::NamedNode(iri.clone())),
        Term::BlankNode(node) => Some(NamedOrBlankNode::BlankNode(node.clone())),
        _ => None,
    }
}

/// The rules to execute: those of the given rule sets and of the rule sets
/// they include, or every rule of the shapes graph if no rule set is given.
/// Deactivated rules are left out.
///
/// A rule or rule set that asks for a rule processor, and a rule that
/// cannot be executed, is a failure here, before anything is inferred.
fn selected(shapes: &Compiled, rule_sets: &[Term]) -> Check<Vec<RuleId>> {
    let unknown_processor = |what: &str, node: &Term, processor: &Term| {
        rule_failure(format!(
            "{what} {node} asks for the rule processor {processor}, which this engine does not have"
        ))
    };
    let mut rules: Vec<RuleId> = if rule_sets.is_empty() {
        // The default rule set has every rule, so what any rule set asks
        // for applies to it.
        let mut sets: Vec<&Term> = shapes.rule_sets.keys().collect();
        sets.sort_by_cached_key(|node| node.to_string());
        for node in sets {
            if let Some(processor) = &shapes.rule_sets[node].processor {
                return Err(unknown_processor("rule set", node, processor));
            }
        }
        (0..shapes.rules.len()).collect()
    } else {
        let mut rules = Vec::new();
        let mut seen = HashSet::new();
        let mut queue: Vec<&Term> = rule_sets.iter().collect();
        while let Some(node) = queue.pop() {
            if !seen.insert(node) {
                continue;
            }
            let Some(set) = shapes.rule_sets.get(node) else {
                return Err(fail(
                    FailureKind::IllFormedShapesGraph,
                    format!("{node} is not a rule set (sh:RuleSet) of the shapes graph"),
                ));
            };
            if let Some(problem) = &set.problem {
                return Err(fail(
                    FailureKind::IllFormedShapesGraph,
                    format!("rule set {node}: {problem}"),
                ));
            }
            if let Some(processor) = &set.processor {
                return Err(unknown_processor("rule set", node, processor));
            }
            rules.extend(&set.rules);
            queue.extend(&set.includes);
        }
        rules.sort_unstable();
        rules.dedup();
        rules
    };
    rules.retain(|id| !shapes.rules[*id].deactivated);
    for &id in &rules {
        let rule = &shapes.rules[id];
        if let Some(processor) = &rule.processor {
            return Err(unknown_processor("rule", &rule.node, processor));
        }
        if let Err(problem) = &rule.kind {
            return Err(kind_failure(problem));
        }
    }
    Ok(rules)
}

/// The rule sets that the shapes graph asks for with `sh:entailment`:
/// `None` if it does not ask for any entailment, an empty list for all the
/// rules of the shapes graph.
pub(crate) fn entailment(shapes: &Compiled) -> Check<Option<Vec<Term>>> {
    if shapes.entailment.is_empty() {
        return Ok(None);
    }
    let mut rule_sets = Vec::new();
    let mut all = false;
    for regime in &shapes.entailment {
        if is_iri(regime, sh::RULES_ENTAILMENT) {
            all = true;
        } else if regime.is_named_node() && shapes.rule_sets.contains_key(regime) {
            rule_sets.push(regime.clone());
        } else {
            return Err(fail(
                FailureKind::Unsupported,
                format!(
                    "the entailment regime {regime} (sh:entailment) is not supported: it is neither sh:RulesEntailment nor a rule set of the shapes graph"
                ),
            ));
        }
    }
    // sh:RulesEntailment executes every rule, whatever else is listed.
    Ok(Some(if all { Vec::new() } else { rule_sets }))
}

/// Executes the rules of `rule_sets`, or all rules if there are none, on
/// the base graph `data`.
pub(crate) fn infer(
    data: &Graph,
    shapes: &Arc<Compiled>,
    options: &Options,
    rule_sets: &[Term],
) -> Result<Inferred, Failure> {
    let mut rules = selected(shapes, rule_sets)?;
    let mut inference = Inference {
        base: data,
        shapes,
        options,
        scope: RuleScope::default(),
        evaluation: data.clone(),
        inferred: Graph::new(),
        count: 0,
        derived: HashSet::new(),
    };
    if !rules.is_empty() {
        inference.scope = RuleScope::new(data);
    }
    // Layer by layer, in ascending order; within a layer by order.
    let rule = |id: &RuleId| &shapes.rules[*id];
    rules.sort_by(|a, b| {
        numeric(&rule(a).layer, &rule(b).layer)
            .then_with(|| numeric(&rule(a).order, &rule(b).order))
            .then_with(|| a.cmp(b))
    });
    for layer in rules.chunk_by(|a, b| numeric(&rule(a).layer, &rule(b).layer).is_eq()) {
        inference.layer(layer)?;
    }
    inference.delete_temporary_triples();
    Ok(Inferred {
        inferred: inference.inferred,
        evaluation: inference.evaluation,
    })
}

/// The state of one execution of a rule set.
struct Inference<'a> {
    base: &'a Graph,
    shapes: &'a Arc<Compiled>,
    options: &'a Options,
    scope: RuleScope,
    evaluation: Graph,
    inferred: Graph,
    /// How many triples have been inferred, including deleted ones.
    count: usize,
    /// The derived triples of the current layer that no rule has inferred.
    derived: HashSet<Triple>,
}

impl Inference<'_> {
    /// A run over the evaluation graph as it is now.
    fn run(&self) -> Run<'_> {
        let mut run = Run::new(&self.evaluation, self.shapes, self.options);
        run.scope = self.scope.clone();
        run
    }

    /// Executes the rules of one layer, which are sorted by order.
    fn layer(&mut self, rules: &[RuleId]) -> Check {
        let shapes = self.shapes;
        let rule = |id: &RuleId| &shapes.rules[*id];

        // The values that the rules expect to find derived.
        let mut expected: Vec<&NamedNode> =
            rules.iter().flat_map(|id| &rule(id).expected).collect();
        expected.sort_unstable_by_key(|predicate| predicate.as_str());
        expected.dedup();
        if !expected.is_empty() {
            let mut triples = Vec::new();
            {
                let mut run = self.run();
                for predicate in expected {
                    run.derived_triples(predicate, &mut triples)?;
                }
            }
            for triple in triples {
                if self.add(&triple)? {
                    self.derived.insert(triple);
                }
            }
        }

        let (once, iterating): (Vec<RuleId>, Vec<RuleId>) =
            rules.iter().partition(|id| rule(id).run_once);
        self.iteration(&once)?;
        if !iterating.is_empty() {
            let mut iterations = 0usize;
            while self.iteration(&iterating)? {
                iterations += 1;
                if iterations >= self.options.max_rule_iterations {
                    return Err(fail(
                        FailureKind::ResourceLimit,
                        format!(
                            "the rules of layer {} still infer triples after {iterations} iterations (Options::max_rule_iterations)",
                            literal::str_value(&rule(&iterating[0]).layer).unwrap_or_default()
                        ),
                    ));
                }
            }
        }

        // Derived values are only there for the rules of the layer.
        let derived: Vec<Triple> = self.derived.drain().collect();
        for triple in &derived {
            self.delete(triple);
        }
        Ok(())
    }

    /// One iteration over rules that are sorted by order: the rules of the
    /// same order read the same evaluation graph, and what they infer is
    /// added to it before the rules of the next order are executed. Returns
    /// true if a triple was inferred that was not there before.
    fn iteration(&mut self, rules: &[RuleId]) -> Check<bool> {
        let shapes = self.shapes;
        let rule = |id: &RuleId| &shapes.rules[*id];
        let mut changed = false;
        for group in rules.chunk_by(|a, b| numeric(&rule(a).order, &rule(b).order).is_eq()) {
            let mut triples = Vec::new();
            {
                let mut run = self.run();
                for id in group {
                    run.execute_rule(rule(id), &mut triples)?;
                }
            }
            for triple in &triples {
                // A rule that infers a derived triple makes it permanent.
                if self.derived.remove(triple) {
                    continue;
                }
                changed |= self.add(triple)?;
            }
        }
        Ok(changed)
    }

    /// Adds a triple to the inference graph unless the evaluation graph has
    /// it already. Returns true if it was added.
    fn add(&mut self, triple: &Triple) -> Check<bool> {
        if self.base.contains_triple(triple) || !self.inferred.insert(triple) {
            return Ok(false);
        }
        self.evaluation.insert(triple);
        self.count += 1;
        if self.count > self.options.max_inferred_triples {
            return Err(fail(
                FailureKind::ResourceLimit,
                format!(
                    "the rules inferred more than {} triples (Options::max_inferred_triples)",
                    self.options.max_inferred_triples
                ),
            ));
        }
        Ok(true)
    }

    /// Removes an inferred triple from the inference graph.
    fn remove(&mut self, triple: &Triple) {
        if self.inferred.remove(triple) {
            self.evaluation.remove(triple);
        }
    }

    /// Deletes an inferred triple together with its triple annotations: the
    /// inferred reifiers of the triple and, for a reifier that reifies
    /// nothing else, what is inferred about it.
    fn delete(&mut self, triple: &Triple) {
        if !self.inferred.contains_triple(triple) {
            return;
        }
        self.remove(triple);
        let term = Term::Triple(Box::new(triple.clone()));
        for reifier in self.inferred.subjects(rdf::REIFIES, &term) {
            let Some(subject) = as_subject(&reifier) else {
                continue;
            };
            self.remove(&Triple::new(
                subject.clone(),
                named(rdf::REIFIES),
                term.clone(),
            ));
            if !self.evaluation.objects(&reifier, rdf::REIFIES).is_empty() {
                continue;
            }
            for (predicate, object) in self.inferred.outgoing(&reifier) {
                self.remove(&Triple::new(subject.clone(), predicate, object));
            }
        }
    }

    /// Deletes the temporary triples: the inferred triples that have an
    /// inferred reifier with `sh:tempTriple true`.
    fn delete_temporary_triples(&mut self) {
        let mut temporary = Vec::new();
        for (reifier, flag) in self.inferred.with_predicate(sh::TEMP_TRIPLE) {
            if !literal::is_true(&flag) {
                continue;
            }
            for reified in self.evaluation.objects(&reifier, rdf::REIFIES) {
                if let Term::Triple(triple) = reified {
                    temporary.push(*triple);
                }
            }
        }
        for triple in &temporary {
            self.delete(triple);
        }
    }
}

impl Run<'_> {
    /// Executes a rule on the data graph of this run, which is the
    /// evaluation graph, and collects the triples it infers.
    fn execute_rule(&mut self, rule: &Rule, triples: &mut Vec<Triple>) -> Check {
        let kind = rule.kind.as_ref().map_err(kind_failure)?;
        let in_rule = |failure: Failure| failure.within(format!("rule {}", rule.node));
        if !rule.shape_rule {
            return self.execute_for(kind, None, triples).map_err(in_rule);
        }
        let focus_nodes = self.focus_nodes(rule).map_err(in_rule)?;
        for focus in &focus_nodes {
            self.execute_for(kind, Some(focus), triples)
                .map_err(|failure| in_rule(failure.at_focus(focus)))?;
        }
        Ok(())
    }

    /// The focus nodes of a shape rule: the target nodes of the shapes that
    /// link to it, without those for which the shape is deactivated, that
    /// conform to the conditions of the rule.
    fn focus_nodes(&mut self, rule: &Rule) -> Check<TermSet> {
        let shapes = self.shapes;
        let mut targets = TermSet::new();
        for &id in &rule.shapes {
            let shape = &shapes.shapes[id];
            if let Some(problem) = &shape.problem {
                return Err(problem_failure(problem).located(&shape.node, None));
            }
            for node in self.targets(id)?.iter() {
                if targets.contains(node) {
                    continue;
                }
                if let Some(deactivated) = &shape.deactivated {
                    if self
                        .eval_flag(deactivated, node)
                        .map_err(|f| f.located(&shape.node, Some(node)))?
                    {
                        continue;
                    }
                }
                targets.insert(node.clone());
            }
        }
        if rule.conditions.is_empty() {
            return Ok(targets);
        }
        let mut focus_nodes = TermSet::new();
        'targets: for node in targets {
            for &condition in &rule.conditions {
                if !self.conforms(condition, &node, true)? {
                    continue 'targets;
                }
            }
            focus_nodes.insert(node);
        }
        Ok(focus_nodes)
    }

    /// Executes a rule for one focus node, or without one for a global rule.
    fn execute_for(
        &mut self,
        kind: &RuleKind,
        focus: Option<&Term>,
        triples: &mut Vec<Triple>,
    ) -> Check {
        match kind {
            RuleKind::Construct { query, parameters } => {
                let mut prebound: Vec<(&str, &Term)> =
                    focus.map(|focus| ("this", focus)).into_iter().collect();
                prebound.extend(
                    parameters
                        .iter()
                        .map(|(name, value)| (name.as_str(), value)),
                );
                triples
                    .extend(self.query(|engine, data| query.construct(engine, data, &prebound))?);
            }
            RuleKind::Triple {
                subject,
                predicate,
                object,
            } => {
                let subjects = self.rule_nodes(subject.as_ref(), focus)?;
                let predicates = self.rule_nodes(predicate.as_ref(), focus)?;
                let objects = self.rule_nodes(object.as_ref(), focus)?;
                // Combinations that are not triples are skipped.
                for subject in subjects.iter().filter_map(as_subject) {
                    for predicate in &predicates {
                        let Term::NamedNode(predicate) = predicate else {
                            continue;
                        };
                        for object in &objects {
                            triples.push(Triple::new(
                                subject.clone(),
                                predicate.clone(),
                                object.clone(),
                            ));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The nodes of one position of a triple rule: the output of its
    /// expression, or the focus node if there is no expression.
    fn rule_nodes(&mut self, expr: Option<&Expr>, focus: Option<&Term>) -> Check<Vec<Term>> {
        match expr {
            Some(expr) => self.eval(expr, focus, Scope::Empty),
            None => Ok(focus.cloned().into_iter().collect()),
        }
    }

    /// The derived triples for a predicate: for every focus node of a
    /// property shape that has the predicate as its path, the values that
    /// `sh:values` and `sh:defaultValue` add to the ones in the data graph.
    fn derived_triples(&mut self, predicate: &NamedNode, triples: &mut Vec<Triple>) -> Check {
        let shapes = self.shapes;
        let Some(candidates) = shapes.derived.get(predicate) else {
            return Ok(());
        };
        let mut nodes = TermSet::new();
        for &id in candidates {
            nodes.extend(self.targets(id)?.iter().cloned());
            for &parent in &shapes.parents[id] {
                if shapes.shapes[parent].path.is_none() {
                    nodes.extend(self.targets(parent)?.iter().cloned());
                }
            }
        }
        let path = Path::Predicate(predicate.clone());
        for node in &nodes {
            let Some(subject) = as_subject(node) else {
                continue;
            };
            for value in self.path_values(&path, node)? {
                if !self.data.contains(node, predicate.as_str(), &value) {
                    triples.push(Triple::new(subject.clone(), predicate.clone(), value));
                }
            }
        }
        Ok(())
    }
}
