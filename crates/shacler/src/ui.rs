//! The orderings that SHACL 1.2 UI defines over a shapes graph: the order
//! in which the property shapes and property groups of a node shape are
//! presented, the precedence of the property shapes that have a property
//! role, and the columns of a table viewer.
//!
//! These are functions of the shapes graph alone. Nothing is validated and
//! no data graph is read, so `shui:hidden`, which depends on the node that
//! is shown, is not applied: hidden shapes and groups are part of the
//! orderings.
//!
//! Where two members of a sequence have the same order, or none, they are
//! put in the order of their identifiers, IRIs before blank nodes. The
//! specification suggests ordering by label first and allows other rules;
//! labels depend on language preferences, which this module does not read.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::literal;
use crate::rdf::{Graph, Term, TermSet, named};
use crate::vocab::{rdf, rdfs, sh, shui, xsd};

/// A member of a presentation order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A property shape.
    Property(Term),
    /// A property group with what is presented inside it: its property
    /// shapes and the groups nested in it, in order.
    Group {
        /// The group's node in the shapes graph.
        group: Term,
        /// The members of the group, first to last.
        members: Vec<Entry>,
    },
}

/// The value of a property that has exactly one.
fn single(graph: &Graph, node: &Term, predicate: &str) -> Option<Term> {
    let mut values = graph.objects(node, predicate);
    match values.len() {
        1 => values.pop(),
        _ => None,
    }
}

/// The value of `sh:order` at a node, if it is one number.
fn order_of(graph: &Graph, node: &Term) -> Option<Term> {
    numeric(single(graph, node, sh::ORDER)?)
}

fn numeric(value: Term) -> Option<Term> {
    match &value {
        Term::Literal(number)
            if matches!(number.datatype().as_str(), xsd::INTEGER | xsd::DECIMAL)
                && !literal::is_ill_typed(number) =>
        {
            Some(value)
        }
        _ => None,
    }
}

/// `shui:defaultOrder` of the global configuration, if the shapes graph has
/// one such value.
fn default_order(graph: &Graph) -> Option<Term> {
    let mut classes = HashSet::new();
    let mut queue = vec![Term::NamedNode(named(shui::CONFIGURATION))];
    while let Some(class) = queue.pop() {
        if classes.insert(class.clone()) {
            queue.extend(graph.subjects(rdfs::SUB_CLASS_OF, &class));
        }
    }
    let mut orders = TermSet::new();
    for class in &classes {
        for configuration in graph.subjects(rdf::TYPE, class) {
            orders.extend(graph.objects(&configuration, shui::DEFAULT_ORDER));
        }
    }
    match orders.as_slice() {
        [only] => numeric(only.clone()),
        _ => None,
    }
}

/// Ascending by order, members without one last; then by identifier.
fn by_order(a: &(Option<Term>, Term), b: &(Option<Term>, Term)) -> Ordering {
    let identifier = |node: &Term| (node.is_blank_node(), node.to_string());
    let orders = match (&a.0, &b.0) {
        (Some(x), Some(y)) => literal::compare(x, y).unwrap_or(Ordering::Equal),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    };
    orders.then_with(|| identifier(&a.1).cmp(&identifier(&b.1)))
}

fn is_node(term: &Term) -> bool {
    matches!(term, Term::NamedNode(_) | Term::BlankNode(_))
}

/// The group a property group is nested in. A group whose chain of
/// `shui:parentGroup` values leads back to itself has none.
fn parent_group(graph: &Graph, group: &Term) -> Option<Term> {
    let stated = |group: &Term| single(graph, group, shui::PARENT_GROUP).filter(is_node);
    let parent = stated(group)?;
    let mut seen = HashSet::new();
    let mut current = Some(parent.clone());
    while let Some(ancestor) = current {
        if ancestor == *group {
            return None;
        }
        if !seen.insert(ancestor.clone()) {
            break;
        }
        current = stated(&ancestor);
    }
    Some(parent)
}

/// The order in which the property shapes and property groups of a node
/// shape are presented.
///
/// The property shapes are the values of `sh:property` at `node_shape`. One
/// that has a `sh:group` is a member of that group; the others and the
/// groups form the top-level sequence. A group with a `shui:parentGroup` is
/// a member of that group instead. Each sequence is in ascending order of
/// `sh:order`, or of `shui:defaultOrder` of the global configuration where
/// a member has no `sh:order`; members without either come last. Groups
/// that hold none of the property shapes are left out.
pub fn presentation_order(shapes: &Graph, node_shape: &Term) -> Vec<Entry> {
    let default = default_order(shapes);
    // The members of each sequence: the top level, and every group.
    let mut sequences: HashMap<Option<Term>, Vec<(Term, bool)>> = HashMap::new();
    let mut groups = HashSet::new();
    let properties: TermSet = shapes
        .objects(node_shape, sh::PROPERTY)
        .into_iter()
        .collect();
    for property in properties {
        let group = single(shapes, &property, sh::GROUP).filter(is_node);
        // The group and the groups it is nested in are presented too.
        let mut nested = group.clone();
        while let Some(current) = nested {
            if !groups.insert(current.clone()) {
                break;
            }
            let parent = parent_group(shapes, &current);
            sequences
                .entry(parent.clone())
                .or_default()
                .push((current, true));
            nested = parent;
        }
        sequences.entry(group).or_default().push((property, false));
    }
    sequence(shapes, &mut sequences, None, default.as_ref())
}

/// The members of the top level or of a group, in order.
fn sequence(
    shapes: &Graph,
    sequences: &mut HashMap<Option<Term>, Vec<(Term, bool)>>,
    container: Option<Term>,
    default: Option<&Term>,
) -> Vec<Entry> {
    let mut members: Vec<((Option<Term>, Term), bool)> = sequences
        .remove(&container)
        .unwrap_or_default()
        .into_iter()
        .map(|(node, is_group)| {
            let order = order_of(shapes, &node).or_else(|| default.cloned());
            ((order, node), is_group)
        })
        .collect();
    members.sort_by(|a, b| by_order(&a.0, &b.0));
    members
        .into_iter()
        .map(|((_, node), is_group)| {
            if is_group {
                Entry::Group {
                    members: sequence(shapes, sequences, Some(node.clone()), default),
                    group: node,
                }
            } else {
                Entry::Property(node)
            }
        })
        .collect()
}

/// The property shapes of a node shape that have a property role, in their
/// order of precedence for that role.
///
/// A property shape has the role through a qualified annotation, a value of
/// `shui:propertyRole` that itself has the role as its `shui:propertyRole`
/// together with a `sh:order`, or directly, with the role as the value of
/// `shui:propertyRole`. A direct annotation whose triple has a reifier with
/// a `sh:order` counts as qualified. The shapes with a qualified annotation
/// come first, in ascending order of the `sh:order` of the annotation; the
/// shapes with a direct annotation follow.
pub fn role_precedence(shapes: &Graph, node_shape: &Term, role: &Term) -> Vec<Term> {
    let role_property = named(shui::PROPERTY_ROLE);
    let mut qualified: Vec<(Option<Term>, Term)> = Vec::new();
    let mut direct: Vec<(Option<Term>, Term)> = Vec::new();
    let properties: TermSet = shapes
        .objects(node_shape, sh::PROPERTY)
        .into_iter()
        .collect();
    for property in properties {
        // The orders of the annotations that give this shape the role.
        let mut orders: Vec<Option<Term>> = Vec::new();
        let mut is_direct = false;
        for value in shapes.objects(&property, shui::PROPERTY_ROLE) {
            if value == *role {
                let annotated: Vec<Term> = shapes
                    .reifiers(&property, &role_property, &value)
                    .iter()
                    .filter_map(|reifier| order_of(shapes, reifier))
                    .collect();
                if annotated.is_empty() {
                    is_direct = true;
                } else {
                    orders.extend(annotated.into_iter().map(Some));
                }
            } else if shapes.contains(&value, shui::PROPERTY_ROLE, role) {
                orders.push(order_of(shapes, &value));
            }
        }
        // With several annotations, the one that puts the shape first counts.
        let best = orders
            .into_iter()
            .map(|order| (order, property.clone()))
            .min_by(by_order);
        match best {
            Some(entry) => qualified.push(entry),
            None if is_direct => direct.push((None, property)),
            None => {}
        }
    }
    qualified.sort_by(by_order);
    direct.sort_by(by_order);
    qualified
        .into_iter()
        .chain(direct)
        .map(|(_, property)| property)
        .collect()
}

/// The columns of a table viewer (`shui:ValueTableViewer`): the property
/// shapes of the node shapes that `property_shape` names with `sh:node`, in
/// their presentation order. A property group does not make a column; its
/// property shapes do, where the group stands in the order.
pub fn table_columns(shapes: &Graph, property_shape: &Term) -> Vec<Term> {
    fn flatten(entries: Vec<Entry>, columns: &mut Vec<Term>) {
        for entry in entries {
            match entry {
                Entry::Property(property) => columns.push(property),
                Entry::Group { members, .. } => flatten(members, columns),
            }
        }
    }
    let mut rows: Vec<Term> = shapes.objects(property_shape, sh::NODE);
    rows.sort_by_cached_key(|node| (node.is_blank_node(), node.to_string()));
    rows.dedup();
    let mut columns = Vec::new();
    for row in &rows {
        flatten(presentation_order(shapes, row), &mut columns);
    }
    columns
}
