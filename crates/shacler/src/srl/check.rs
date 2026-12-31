//! What a rule set has to satisfy before it is evaluated: every rule is
//! well-formed, and the rules can be stratified.
//!
//! The definitions are those of the sections "Well-formedness Conditions",
//! "Rule Dependency" and "Stratification" of the specification.

use std::collections::{BTreeSet, HashMap};

use super::ast::{Aggregate, Element, Node, Rule, TripleNode};

type Variables = BTreeSet<String>;

/// The first well-formedness condition a rule breaks, if any.
pub(super) fn well_formed(rule: &Rule) -> Result<(), String> {
    let (in_scope, _) = sequence(&rule.body, Variables::new(), Variables::new())?;
    localized_blank_nodes(&rule.body, &mut HashMap::new(), &mut 0)?;
    for template in &rule.head {
        for name in template.variables() {
            if !in_scope.contains(name) {
                return Err(format!(
                    "the variable ?{name} of the head has no value: it is not set by a triple pattern, a SET or a GROUP of the body"
                ));
            }
        }
    }
    Ok(())
}

/// Checks that no blank node occurs in more than one triple pattern block:
/// a maximal run of adjacent triple patterns. The blocks are those of
/// `tpBlocks` in the section "Use of Blank Nodes", numbered left to right
/// through `blocks`, those inside a NOT or a GROUP included; `block_of` is
/// the block in which each blank node was first seen.
fn localized_blank_nodes(
    elements: &[Element],
    block_of: &mut HashMap<usize, usize>,
    blocks: &mut usize,
) -> Result<(), String> {
    let mut in_block = false;
    for element in elements {
        match element {
            Element::Triple(pattern) => {
                if !in_block {
                    *blocks += 1;
                    in_block = true;
                }
                let block = *blocks;
                let mut shared = false;
                pattern.visit(&mut |node| {
                    if let Node::Blank(id) = node {
                        shared |= *block_of.entry(*id).or_insert(block) != block;
                    }
                });
                if shared {
                    return Err("a blank node is used in more than one block of triple patterns: a FILTER, SET, NOT or GROUP ends a block, and a NOT or GROUP has blocks of its own; use a variable instead".to_owned());
                }
            }
            Element::Not { inner, .. } => {
                in_block = false;
                localized_blank_nodes(inner, block_of, blocks)?;
            }
            Element::Group { pattern, .. } => {
                in_block = false;
                localized_blank_nodes(pattern, block_of, blocks)?;
            }
            Element::Filter(_) | Element::Set { .. } => in_block = false,
        }
    }
    Ok(())
}

fn in_use_message(name: &str) -> String {
    format!(
        "the variable ?{name} is used again: it was used inside an earlier NOT or GROUP, or is hidden from this GROUP because it is not one of its keys"
    )
}

/// Checks a sequence of rule elements that starts with the variables
/// `in_scope` having a value and the names `in_use` taken. Returns the two
/// sets as they are after the last element.
fn sequence(
    elements: &[Element],
    mut in_scope: Variables,
    mut in_use: Variables,
) -> Result<(Variables, Variables), String> {
    let has_value = |expression: &super::ast::Expr, in_scope: &Variables, place: &str| {
        let mut missing = None;
        expression.variables(&mut |name| {
            if missing.is_none() && !in_scope.contains(name) {
                missing = Some(name.to_owned());
            }
        });
        match missing {
            Some(name) => Err(format!(
                "the variable ?{name} has no value where the {place} uses it"
            )),
            None => Ok(()),
        }
    };
    for element in elements {
        match element {
            Element::Triple(pattern) => {
                for name in pattern.variables() {
                    if in_use.contains(name) {
                        return Err(in_use_message(name));
                    }
                    in_scope.insert(name.to_owned());
                }
            }
            Element::Filter(expression) => has_value(expression, &in_scope, "FILTER")?,
            Element::Set {
                variable,
                expression,
            } => {
                has_value(expression, &in_scope, "SET")?;
                if in_scope.contains(variable) {
                    return Err(format!(
                        "SET assigns the variable ?{variable}, which already has a value"
                    ));
                }
                if in_use.contains(variable) {
                    return Err(in_use_message(variable));
                }
                in_scope.insert(variable.clone());
            }
            Element::Not { inner, .. } => {
                let (inner_scope, inner_use) = sequence(inner, in_scope.clone(), in_use.clone())?;
                in_use.extend(
                    inner_scope
                        .into_iter()
                        .chain(inner_use)
                        .filter(|name| !in_scope.contains(name)),
                );
            }
            Element::Group {
                keys,
                pattern,
                aggregates,
            } => {
                // The pattern sees the keys that have a value; the other
                // variables that have one are hidden from it.
                let visible: Variables = keys
                    .iter()
                    .filter(|key| in_scope.contains(*key))
                    .cloned()
                    .collect();
                let mut hidden = in_use.clone();
                hidden.extend(in_scope.iter().filter(|name| !keys.contains(name)).cloned());
                let (pattern_scope, pattern_use) = sequence(pattern, visible, hidden)?;
                for key in keys {
                    if !pattern_scope.contains(key) {
                        return Err(format!(
                            "the group key ?{key} has no value in the group pattern"
                        ));
                    }
                }
                let mut assigned = Variables::new();
                for (variable, Aggregate { argument, .. }) in aggregates {
                    if in_scope.contains(variable) || pattern_scope.contains(variable) {
                        return Err(format!(
                            "the aggregation assigns the variable ?{variable}, which already has a value"
                        ));
                    }
                    if in_use.contains(variable) || pattern_use.contains(variable) {
                        return Err(in_use_message(variable));
                    }
                    if !assigned.insert(variable.clone()) {
                        return Err(format!("two aggregations assign the variable ?{variable}"));
                    }
                    if let Some(argument) = argument {
                        if !pattern_scope.contains(argument) {
                            return Err(format!(
                                "the variable ?{argument} has no value in the group pattern, where the aggregation uses it"
                            ));
                        }
                    }
                }
                in_scope.extend(keys.iter().cloned());
                in_scope.extend(assigned);
                in_use.extend(
                    pattern_scope
                        .into_iter()
                        .chain(pattern_use)
                        .filter(|name| !in_scope.contains(name)),
                );
            }
        }
    }
    Ok((in_scope, in_use))
}

// Dependencies between rules.

/// A term of a triple pattern or template, for deciding whether a pattern
/// can match a triple that a template generates.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Shape {
    /// A variable of the pattern or of the template; blank nodes of a
    /// pattern are variables too.
    Variable(Key),
    /// An IRI or literal, or the fresh blank node that a blank node of a
    /// template stands for.
    Constant(Node),
    Triple(Box<[Shape; 3]>),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Pattern(String),
    PatternBlank(usize),
    Template(String),
}

fn shape(node: &Node, template: bool) -> Shape {
    match node {
        Node::Iri(_) | Node::Literal(_) => Shape::Constant(node.clone()),
        Node::Var(name) if template => Shape::Variable(Key::Template(name.clone())),
        Node::Var(name) => Shape::Variable(Key::Pattern(name.clone())),
        Node::Blank(_) if template => Shape::Constant(node.clone()),
        Node::Blank(id) => Shape::Variable(Key::PatternBlank(*id)),
        Node::Triple(triple) => Shape::Triple(Box::new(shapes(triple, template))),
    }
}

fn shapes(triple: &TripleNode, template: bool) -> [Shape; 3] {
    [
        shape(&triple.subject, template),
        shape(&triple.predicate, template),
        shape(&triple.object, template),
    ]
}

/// What a variable stands for, following the bindings made so far.
fn walk<'a>(mut shape: &'a Shape, bindings: &'a HashMap<Key, Shape>) -> &'a Shape {
    while let Shape::Variable(key) = shape {
        match bindings.get(key) {
            Some(bound) => shape = bound,
            None => break,
        }
    }
    shape
}

fn occurs(key: &Key, shape: &Shape, bindings: &HashMap<Key, Shape>) -> bool {
    match walk(shape, bindings) {
        Shape::Variable(other) => other == key,
        Shape::Constant(_) => false,
        Shape::Triple(parts) => parts.iter().any(|part| occurs(key, part, bindings)),
    }
}

fn unify(a: &Shape, b: &Shape, bindings: &mut HashMap<Key, Shape>) -> bool {
    let a = walk(a, bindings).clone();
    let b = walk(b, bindings).clone();
    match (a, b) {
        (Shape::Variable(x), Shape::Variable(y)) if x == y => true,
        (Shape::Variable(key), other) | (other, Shape::Variable(key)) => {
            // No term contains itself.
            if occurs(&key, &other, bindings) {
                return false;
            }
            bindings.insert(key, other);
            true
        }
        (Shape::Constant(x), Shape::Constant(y)) => x == y,
        (Shape::Triple(x), Shape::Triple(y)) => {
            x.iter().zip(y.iter()).all(|(x, y)| unify(x, y, bindings))
        }
        _ => false,
    }
}

/// True if the template can generate a triple that the pattern matches.
fn matches(pattern: &TripleNode, template: &TripleNode) -> bool {
    // A literal or a triple term is never the subject of a triple, so a
    // pattern or template that has one there matches or generates nothing.
    let never = |triple: &TripleNode| matches!(triple.subject, Node::Literal(_) | Node::Triple(_));
    if never(pattern) || never(template) {
        return false;
    }
    let mut bindings = HashMap::new();
    shapes(pattern, false)
        .iter()
        .zip(shapes(template, true).iter())
        .all(|(pattern, template)| unify(pattern, template, &mut bindings))
}

/// The triple patterns among rule elements.
fn triples(elements: &[Element]) -> impl Iterator<Item = &TripleNode> {
    elements.iter().filter_map(|element| match element {
        Element::Triple(pattern) => Some(pattern),
        _ => None,
    })
}

/// The triple patterns of a rule that make it depend on other rules, each
/// with whether the dependency is closed.
fn dependent_patterns(rule: &Rule) -> Vec<(&TripleNode, bool)> {
    let mut patterns = Vec::new();
    // A body that is matched against the base graph depends on no rule.
    if rule.ground {
        return patterns;
    }
    let run_once = rule.run_once();
    for element in &rule.body {
        match element {
            Element::Triple(pattern) => patterns.push((pattern, run_once)),
            Element::Not {
                ground: false,
                inner,
            } => patterns.extend(triples(inner).map(|p| (p, true))),
            Element::Group { pattern, .. } => {
                patterns.extend(triples(pattern).map(|p| (p, true)));
            }
            Element::Not { ground: true, .. } | Element::Filter(_) | Element::Set { .. } => {}
        }
    }
    patterns
}

/// A dependency of one rule on another, by index into the rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Dependency {
    pub rule: usize,
    pub on: usize,
    /// True if `on` has to be complete before `rule` is evaluated.
    pub closed: bool,
}

/// The dependency graph of the rules: its edges.
pub(super) fn dependencies(rules: &[Rule]) -> Vec<Dependency> {
    let mut edges: Vec<Dependency> = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        for (pattern, closed) in dependent_patterns(rule) {
            for (other, generator) in rules.iter().enumerate() {
                if !generator
                    .head
                    .iter()
                    .any(|template| matches(pattern, template))
                {
                    continue;
                }
                match edges
                    .iter_mut()
                    .find(|edge| edge.rule == index && edge.on == other)
                {
                    // A closed dependency overrides an open one.
                    Some(edge) => edge.closed |= closed,
                    None => edges.push(Dependency {
                        rule: index,
                        on: other,
                        closed,
                    }),
                }
            }
        }
    }
    edges
}

/// A stratification layer: the rules to evaluate once, then the rules to
/// evaluate until they infer nothing new. Both by index, in document order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Stratum {
    pub once: Vec<usize>,
    pub general: Vec<usize>,
}

/// A stratification of the rules, or the rule at which a cycle through a
/// closed dependency was found.
pub(super) fn stratify(rules: &[Rule], edges: &[Dependency]) -> Result<Vec<Stratum>, usize> {
    let mut stratum = vec![0usize; rules.len()];
    // A rule cannot be higher than the number of rules unless a closed
    // dependency is part of a cycle.
    let limit = rules.len() + 1;
    let mut changed = true;
    while changed {
        changed = false;
        for edge in edges {
            let needed = stratum[edge.on] + usize::from(edge.closed);
            if stratum[edge.rule] < needed {
                if needed > limit {
                    return Err(edge.rule);
                }
                stratum[edge.rule] = needed;
                changed = true;
            }
        }
    }
    let layers = stratum.iter().max().map_or(0, |highest| highest + 1);
    let mut strata = vec![Stratum::default(); layers];
    for (index, rule) in rules.iter().enumerate() {
        let layer = &mut strata[stratum[index]];
        if rule.run_once() {
            layer.once.push(index);
        } else {
            layer.general.push(index);
        }
    }
    Ok(strata)
}
