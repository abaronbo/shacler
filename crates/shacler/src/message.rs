//! Messages for results whose shape declares no `sh:message`.
//!
//! SHACL leaves these to the implementation. They state the rule that was
//! broken, in the same terms as the constraint parameter.

use crate::ir::{Compiled, Constraint, ConstraintKind, NodeKinds, RangeOp, ShapeId};
use crate::path::Path;
use crate::rdf::{NamedNode, Term};
use crate::vocab::{rdf, rdfs, sh, xsd};

/// Namespaces abbreviated when showing terms to people.
const PREFIXES: [(&str, &str); 4] = [
    ("sh", sh::NS),
    ("xsd", xsd::NS),
    ("rdf", rdf::NS),
    ("rdfs", rdfs::NS),
];

/// An IRI for display: abbreviated if it is in a well-known namespace,
/// otherwise in angle brackets.
pub fn display_iri(iri: &str) -> String {
    for (prefix, namespace) in PREFIXES {
        if let Some(local) = iri.strip_prefix(namespace) {
            return format!("{prefix}:{local}");
        }
    }
    format!("<{iri}>")
}

/// A term for display. Numbers and booleans are shown bare, other literals
/// quoted with their language tag or abbreviated datatype.
pub fn display_term(term: &Term) -> String {
    match term {
        Term::NamedNode(n) => display_iri(n.as_str()),
        Term::Literal(literal) => {
            let value = literal.value();
            let datatype = literal.datatype();
            let datatype = datatype.as_str();
            if let Some(language) = literal.language() {
                return match literal.direction() {
                    Some(direction) => format!("\"{value}\"@{language}--{direction}"),
                    None => format!("\"{value}\"@{language}"),
                };
            }
            let bare = matches!(
                datatype,
                xsd::INTEGER | xsd::DECIMAL | xsd::DOUBLE | xsd::BOOLEAN
            ) && !crate::literal::is_ill_typed(literal);
            if bare {
                value.to_owned()
            } else if datatype == xsd::STRING {
                format!("\"{value}\"")
            } else {
                format!("\"{value}\"^^{}", display_iri(datatype))
            }
        }
        other => other.to_string(),
    }
}

fn shape_name(shapes: &Compiled, id: ShapeId) -> String {
    match &shapes.shapes[id].node {
        Term::NamedNode(n) => format!("shape {}", display_iri(n.as_str())),
        _ => "the nested shape".to_owned(),
    }
}

fn plural(n: i128, word: &str) -> String {
    if n == 1 {
        format!("{n} {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// "a", "a or b", "a, b or c"
fn one_of(items: Vec<String>) -> String {
    match items.as_slice() {
        [] => "nothing".to_owned(),
        [only] => only.clone(),
        [init @ .., last] => format!("{} or {last}", init.join(", ")),
    }
}

fn terms(items: &[Term]) -> Vec<String> {
    items.iter().map(display_term).collect()
}

fn iris(items: &[NamedNode]) -> Vec<String> {
    items.iter().map(|n| display_iri(n.as_str())).collect()
}

/// The message for a result of the given constraint.
///
/// `path` is the result path where it differs from the shape's own, which is
/// the offending predicate for `sh:closed`.
pub(crate) fn default_message(
    shapes: &Compiled,
    constraint: &Constraint,
    path: Option<&Path>,
    source_constraint: Option<&Term>,
) -> String {
    use ConstraintKind as K;
    match &constraint.kind {
        K::Class(classes) => format!("Value must be an instance of {}", one_of(terms(classes))),
        K::Datatype(datatypes) => format!(
            "Value must be a valid literal of datatype {}",
            one_of(iris(datatypes))
        ),
        K::NodeKind(kinds) => {
            let mut names = Vec::new();
            for (bit, name) in [
                (NodeKinds::IRI, "an IRI"),
                (NodeKinds::BLANK_NODE, "a blank node"),
                (NodeKinds::LITERAL, "a literal"),
                (NodeKinds::TRIPLE_TERM, "a triple term"),
            ] {
                if kinds.0 & bit != 0 {
                    names.push(name.to_owned());
                }
            }
            format!("Value must be {}", one_of(names))
        }
        K::MinCount(n) => format!("Must have at least {}", plural(*n, "value")),
        K::MaxCount(n) => format!("Must have at most {}", plural(*n, "value")),
        K::Range(op, bound) => {
            let relation = match op {
                RangeOp::MinExclusive => "greater than",
                RangeOp::MinInclusive => "greater than or equal to",
                RangeOp::MaxExclusive => "less than",
                RangeOp::MaxInclusive => "less than or equal to",
            };
            format!("Value must be {relation} {}", display_term(bound))
        }
        K::MinLength(n) => format!("Value must be at least {} long", plural(*n, "character")),
        K::MaxLength(n) => format!("Value must be at most {} long", plural(*n, "character")),
        K::Pattern(regex) => format!("Value must match the pattern \"{}\"", regex.as_str()),
        K::SingleLine(_) => "Value must not contain line breaks".to_owned(),
        K::LanguageIn(ranges) => format!(
            "Value must have a language tag matching {}",
            one_of(ranges.clone())
        ),
        K::UniqueLang(_) => "Each language may be used by at most one value".to_owned(),
        K::MemberShape(shape) => format!(
            "Value must be a list whose members all conform to {}",
            shape_name(shapes, *shape)
        ),
        K::MinListLength(n) => {
            format!(
                "Value must be a list with at least {}",
                plural(*n, "member")
            )
        }
        K::MaxListLength(n) => {
            format!("Value must be a list with at most {}", plural(*n, "member"))
        }
        K::UniqueMembers(true) => "Value must be a list without duplicate members".to_owned(),
        K::UniqueMembers(false) => "Value must be a list".to_owned(),
        K::Equals(other) => format!("The values must be the same as the values of {other}"),
        K::Disjoint(other) => format!("Value must not also be a value of {other}"),
        K::SubsetOf(other) => format!("Value must also be a value of {other}"),
        K::LessThan(other) => format!("Value must be less than every value of {other}"),
        K::LessThanOrEquals(other) => {
            format!("Value must be less than or equal to every value of {other}")
        }
        K::Not(shape) => format!("Value must not conform to {}", shape_name(shapes, *shape)),
        K::And(members) => format!(
            "Value must conform to all of the {} listed shapes",
            members.len()
        ),
        K::Or(members) => format!(
            "Value must conform to at least one of the {} listed shapes",
            members.len()
        ),
        K::Xone(members) => format!(
            "Value must conform to exactly one of the {} listed shapes",
            members.len()
        ),
        K::Node(shape) | K::Property(shape) => {
            format!("Value must conform to {}", shape_name(shapes, *shape))
        }
        K::SomeValue(shape) => format!(
            "At least one value must conform to {}",
            shape_name(shapes, *shape)
        ),
        K::QualifiedMin { shape, count, .. } => format!(
            "At least {} must conform to {}",
            plural(*count, "value"),
            shape_name(shapes, *shape)
        ),
        K::QualifiedMax { shape, count, .. } => format!(
            "At most {} may conform to {}",
            plural(*count, "value"),
            shape_name(shapes, *shape)
        ),
        K::Reifier { shape, required } => {
            let shape = shape_name(shapes, *shape);
            if *required {
                format!(
                    "The statement must have a reifier, and every reifier must conform to {shape}"
                )
            } else {
                format!("Every reifier of the statement must conform to {shape}")
            }
        }
        K::Closed { .. } => match path {
            Some(path) => format!("Property {path} is not allowed on this node"),
            None => "The node has a property that is not allowed".to_owned(),
        },
        K::HasValue(term) => format!("Must have the value {}", display_term(term)),
        K::In(members) => {
            const SHOWN: usize = 8;
            let mut shown = terms(&members[..members.len().min(SHOWN)]);
            if members.len() > SHOWN {
                shown.push(format!("{} more", members.len() - SHOWN));
            }
            format!("Value must be one of: {}", shown.join(", "))
        }
        K::RootClass(classes) => format!(
            "Value must be {} or one of its subclasses",
            one_of(terms(classes))
        ),
        K::UniqueValuesFor(properties) => format!(
            "Another target node has the same values for {}",
            iris(properties).join(", ")
        ),
        K::Sparql(sparql) => match &sparql.node {
            Term::NamedNode(n) => format!(
                "The node is reported by SPARQL constraint {}",
                display_iri(n.as_str())
            ),
            _ => "The node is reported by a SPARQL constraint".to_owned(),
        },
        K::Expression(_) => {
            "The expression of the constraint must be true for the value".to_owned()
        }
        K::NodeByExpression(_) => match source_constraint {
            Some(Term::NamedNode(shape)) => {
                format!(
                    "Value must conform to shape {}",
                    display_iri(shape.as_str())
                )
            }
            _ => "Value must conform to the shapes of sh:nodeByExpression".to_owned(),
        },
        K::Component(component) => {
            let parameters: Vec<String> = component
                .parameters
                .iter()
                .map(|(name, value)| format!("{name} = {}", display_term(value)))
                .collect();
            format!(
                "Value does not satisfy constraint component {} ({})",
                display_iri(constraint.component.as_str()),
                parameters.join(", ")
            )
        }
    }
}
