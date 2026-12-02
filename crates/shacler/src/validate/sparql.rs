//! The validators that run SPARQL queries: `sh:sparql` constraints,
//! SPARQL-based constraint components and the query-based node expressions.

use super::components::Context;
use super::expr::Scope;
use super::{Check, Finding, Run, Sink, fail};
use crate::error::FailureKind;
use crate::ir::ConstraintKind;
use crate::literal;
use crate::path::Path;
use crate::rdf::{Literal, Term};
use crate::sparql::{self, Query, Solution};

impl Run<'_> {
    /// Validates the value nodes against a constraint whose validator is a
    /// SPARQL query.
    pub(super) fn execute_query(&mut self, cx: &Context<'_>, sink: &mut Sink<'_>) -> Check {
        match &cx.constraint.kind {
            ConstraintKind::Sparql(constraint) => {
                let prebound = [("this", cx.focus)];
                let rows =
                    self.query(|engine, data| constraint.query.select(engine, data, &prebound))?;
                self.report_solutions(cx, sink, &rows, &prebound, Some(&constraint.node))
            }
            ConstraintKind::Component(constraint) => {
                let mut prebound: Vec<(&str, &Term)> = vec![("this", cx.focus)];
                prebound.extend(
                    constraint
                        .parameters
                        .iter()
                        .map(|(name, value)| (name.as_str(), value)),
                );
                if !constraint.ask {
                    let rows = self
                        .query(|engine, data| constraint.query.select(engine, data, &prebound))?;
                    return self.report_solutions(cx, sink, &rows, &prebound, None);
                }
                // An ASK validator says whether one value node conforms.
                for value in cx.values {
                    prebound.push(("value", value));
                    let conforms =
                        self.query(|engine, data| constraint.query.ask(engine, data, &prebound))?;
                    if !conforms {
                        self.report_solution(cx, sink, &Solution::default(), &prebound, None);
                    }
                    prebound.pop();
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// One result per solution, unless a solution declares a failure.
    fn report_solutions(
        &self,
        cx: &Context<'_>,
        sink: &mut Sink<'_>,
        rows: &[Solution],
        prebound: &[(&str, &Term)],
        source_constraint: Option<&Term>,
    ) -> Check {
        let failed = rows
            .iter()
            .any(|row| row.get("failure").is_some_and(literal::is_true));
        if failed {
            return Err(fail(
                FailureKind::Sparql,
                "a solution of the query binds ?failure to true",
            ));
        }
        for row in rows {
            self.report_solution(cx, sink, row, prebound, source_constraint);
        }
        Ok(())
    }

    /// Maps a solution to a validation result.
    ///
    /// The focus node is always the node being validated, whatever the
    /// solution binds `$this` to: values insertion does not reach every
    /// place where a query can project it.
    fn report_solution(
        &self,
        cx: &Context<'_>,
        sink: &mut Sink<'_>,
        row: &Solution,
        prebound: &[(&str, &Term)],
        source_constraint: Option<&Term>,
    ) {
        let lookup = |name: &str| {
            row.get(name).or_else(|| {
                prebound
                    .iter()
                    .find(|(bound, _)| *bound == name)
                    .map(|(_, term)| *term)
            })
        };
        // ?value, or the value node, which for a node shape is the focus node.
        let value = lookup("value").or(match cx.shape.path {
            None => Some(cx.focus),
            Some(_) => None,
        });
        let path = match row.get("path") {
            Some(Term::NamedNode(predicate)) => Some(Path::Predicate(predicate.clone())),
            _ => None,
        };
        // ?message, then the messages declared for the constraint. Without
        // either, the shape's messages or a generated one are used.
        let messages = if !sink.collecting() {
            None
        } else if let Some(Term::Literal(message)) = row.get("message") {
            Some(vec![message.clone()])
        } else if cx.constraint.messages.is_empty() {
            None
        } else {
            Some(
                cx.constraint
                    .messages
                    .iter()
                    .map(|message| fill_template(message, &lookup))
                    .collect(),
            )
        };
        self.emit_finding(
            sink,
            cx.shape,
            cx.constraint,
            cx.focus,
            Finding {
                value,
                path,
                messages,
                source_constraint,
                source_constraint_copy: &[],
                details: Vec::new(),
            },
        );
    }

    /// Evaluates a select expression or SPARQL expr expression: the bindings
    /// of the variable the query projects. The focus node is pre-bound to
    /// `$this`, and the variables of the scope under their names.
    pub(super) fn eval_query(
        &mut self,
        query: &Query,
        focus: Option<&Term>,
        scope: Scope<'_>,
    ) -> Check<Vec<Term>> {
        let invalid = |name: &str| {
            fail(
                FailureKind::NodeExpression,
                format!("the scope variable \"{name}\" cannot be pre-bound in a SPARQL query"),
            )
        };
        // The arguments of a list parameter function are $arg0, $arg1, ...
        let positions: Vec<String> = match scope {
            Scope::List(arguments) => (0..arguments.len()).map(|i| format!("arg{i}")).collect(),
            _ => Vec::new(),
        };
        let mut prebound: Vec<(&str, &Term)> =
            focus.map(|focus| ("this", focus)).into_iter().collect();
        match scope {
            Scope::Empty => {}
            Scope::Vars(variables) => {
                for (name, term) in variables {
                    if *name == "this" || !sparql::is_variable_name(name) {
                        return Err(invalid(name));
                    }
                    prebound.push((name, term));
                }
            }
            Scope::List(arguments) => {
                for (name, argument) in positions.iter().zip(arguments) {
                    if let Some(term) = argument {
                        prebound.push((name, term));
                    }
                }
            }
            // The key of such an argument is an IRI, and "arg" followed by
            // an IRI is not a variable name.
            Scope::Named(arguments) => {
                if let Some((parameter, _)) = arguments.first() {
                    return Err(invalid(&format!("arg{}", parameter.as_str())));
                }
            }
        }
        let rows = self.query(|engine, data| query.select(engine, data, &prebound))?;
        let Some(variable) = query.projected().first() else {
            return Ok(Vec::new());
        };
        Ok(rows
            .iter()
            .filter_map(|row| row.get(variable).cloned())
            .collect())
    }
}

/// How a term appears inside a message.
fn term_text(term: &Term) -> String {
    match term {
        Term::NamedNode(iri) => iri.as_str().to_owned(),
        Term::Literal(literal) => literal.value().to_owned(),
        other => other.to_string(),
    }
}

/// Replaces `{?name}` and `{$name}` in a message with the value of the
/// variable. A name without a value is left as it is.
fn fill_template<'t>(message: &Literal, lookup: &impl Fn(&str) -> Option<&'t Term>) -> Literal {
    let template = message.value();
    if !template.contains('{') {
        return message.clone();
    }
    let mut text = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        text.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let filled = after.strip_prefix(['?', '$']).and_then(|tail| {
            let close = tail.find('}')?;
            let term = lookup(&tail[..close])?;
            Some((term_text(term), &tail[close + 1..]))
        });
        match filled {
            Some((value, tail)) => {
                text.push_str(&value);
                rest = tail;
            }
            None => {
                text.push('{');
                rest = after;
            }
        }
    }
    text.push_str(rest);
    match (message.language(), message.direction()) {
        (Some(language), Some(direction)) => {
            Literal::new_directional_language_tagged_literal_unchecked(text, language, direction)
        }
        (Some(language), None) => Literal::new_language_tagged_literal_unchecked(text, language),
        _ => Literal::new_typed_literal(text, message.datatype()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdf::named;

    #[test]
    fn fills_message_templates() {
        let lang = Term::Literal(Literal::new_simple_literal("de"));
        let this = Term::NamedNode(named("http://ex/a"));
        let lookup = |name: &str| match name {
            "lang" => Some(&lang),
            "this" => Some(&this),
            _ => None,
        };
        let fill = |text: &str| {
            fill_template(&Literal::new_simple_literal(text), &lookup)
                .value()
                .to_owned()
        };
        assert_eq!(fill("language \"{?lang}\""), "language \"de\"");
        assert_eq!(
            fill("{$this} lacks {$lang}{?lang}"),
            "http://ex/a lacks dede"
        );
        assert_eq!(fill("{?unknown} {lang} {?lang"), "{?unknown} {lang} {?lang");
        assert_eq!(fill("no variables"), "no variables");
        let tagged = Literal::new_language_tagged_literal_unchecked("Sprache {?lang}", "de");
        let filled = fill_template(&tagged, &lookup);
        assert_eq!(filled.value(), "Sprache de");
        assert_eq!(filled.language(), Some("de"));
    }
}
