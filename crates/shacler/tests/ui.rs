//! The orderings of SHACL UI beyond the four W3C tests: nested groups,
//! missing orders, the default order, and the forms of a role annotation.

use shacler::rdf::named;
use shacler::ui::{Entry, presentation_order, properties_with_role, table_columns};
use shacler::{Graph, Term, io};

const PREFIXES: &str = "@prefix sh: <http://www.w3.org/ns/shacl#> .
@prefix shui: <http://www.w3.org/ns/shacl-ui/> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
@prefix ex: <http://ex/> .\n";

fn graph(body: &str) -> Graph {
    io::parse_turtle(&format!("{PREFIXES}{body}"), None).expect("valid Turtle")
}

fn ex(local: &str) -> Term {
    named(&format!("http://ex/{local}")).into()
}

/// An order as text: `a [G b c] d`.
fn show(entries: &[Entry]) -> String {
    let name = |term: &Term| term.to_string().replace("http://ex/", "");
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Property(property) => name(property),
            Entry::Group { group, members } => format!("[{} {}]", name(group), show(members)),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn names(terms: &[Term]) -> String {
    terms
        .iter()
        .map(|term| term.to_string().replace("http://ex/", ""))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn members_without_an_order_come_last_unless_a_default_is_declared() {
    let shapes = "ex:S sh:property ex:description , ex:identifier , ex:name , ex:alias .
        ex:description sh:path ex:d ; sh:order 5 .
        ex:identifier sh:path ex:i ; sh:order -10 .
        ex:name sh:path ex:n .
        ex:alias sh:path ex:a ; sh:order \"soon\" .";
    assert_eq!(
        show(&presentation_order(&graph(shapes), &ex("S"))),
        "<identifier> <description> <alias> <name>"
    );
    let with_default = format!("{shapes} ex:config a shui:Configuration ; shui:defaultOrder 0.0 .");
    assert_eq!(
        show(&presentation_order(&graph(&with_default), &ex("S"))),
        "<identifier> <alias> <name> <description>"
    );
}

#[test]
fn nested_groups_are_ordered_inside_their_parent() {
    let shapes = "ex:S sh:property ex:first , ex:last , ex:born , ex:note .
        ex:first sh:path ex:f ; sh:order 0 ; sh:group ex:Name .
        ex:last sh:path ex:l ; sh:order 1 ; sh:group ex:Name .
        ex:born sh:path ex:b ; sh:order 1 ; sh:group ex:Personal .
        ex:note sh:path ex:n ; sh:order 3 .
        ex:Personal a sh:PropertyGroup ; sh:order 0 .
        ex:Name a sh:PropertyGroup ; shui:parentGroup ex:Personal ; sh:order 0 .
        ex:Empty a sh:PropertyGroup ; sh:order -5 .";
    assert_eq!(
        show(&presentation_order(&graph(shapes), &ex("S"))),
        "[<Personal> [<Name> <first> <last>] <born>] <note>"
    );
    // A parent that only holds a nested group is presented for its sake.
    let only_nested = shapes.replace("sh:group ex:Personal", "");
    assert_eq!(
        show(&presentation_order(&graph(&only_nested), &ex("S"))),
        "[<Personal> [<Name> <first> <last>]] <born> <note>"
    );
}

#[test]
fn groups_in_a_parent_cycle_are_top_level() {
    let shapes = "ex:S sh:property ex:a , ex:b , ex:c .
        ex:a sh:path ex:pa ; sh:order 1 ; sh:group ex:A .
        ex:b sh:path ex:pb ; sh:order 1 ; sh:group ex:B .
        ex:c sh:path ex:pc ; sh:order 1 ; sh:group ex:C .
        ex:A sh:order 1 ; shui:parentGroup ex:B .
        ex:B sh:order 2 ; shui:parentGroup ex:A .
        ex:C sh:order 3 ; shui:parentGroup ex:A .";
    // A and B ignore their parents; C leads into the cycle but is not in it.
    assert_eq!(
        show(&presentation_order(&graph(shapes), &ex("S"))),
        "[<A> <a> [<C> <c>]] [<B> <b>]"
    );
}

#[test]
fn a_role_is_given_by_a_shui_property_role_annotation() {
    // The removed qualified annotation, a resource with a role and an
    // sh:order, no longer gives a role; neither does a path of rdfs:label.
    let shapes = "ex:S sh:property ex:late , ex:early , ex:unordered , ex:qualified , ex:plain , ex:other .
        ex:late sh:path ex:p1 ; sh:order 2 ; shui:propertyRole shui:LabelRole .
        ex:early sh:path ex:p2 ; sh:order -5 ; shui:propertyRole shui:LabelRole , shui:IconRole .
        ex:unordered sh:path ex:p3 ; shui:propertyRole shui:LabelRole .
        ex:qualified sh:path ex:p4 ; shui:propertyRole [ shui:propertyRole shui:LabelRole ; sh:order 0 ] .
        ex:plain sh:path <http://www.w3.org/2000/01/rdf-schema#label> ; sh:order 0 .
        ex:other sh:path ex:p6 ; shui:propertyRole shui:IconRole .
        ex:T sh:property ex:late .";
    let graph = graph(shapes);
    let role =
        |local: &str| -> Term { named(&format!("http://www.w3.org/ns/shacl-ui/{local}")).into() };
    // In ascending sh:order of the property shape; without one, last.
    assert_eq!(
        names(&properties_with_role(&graph, &ex("S"), &role("LabelRole"))),
        "<early> <late> <unordered>"
    );
    assert_eq!(
        names(&properties_with_role(&graph, &ex("S"), &role("IconRole"))),
        "<early> <other>"
    );
    assert!(properties_with_role(&graph, &ex("S"), &role("DescriptionRole")).is_empty());
    // Only the property shapes of the node shape asked about.
    assert_eq!(
        names(&properties_with_role(&graph, &ex("T"), &role("LabelRole"))),
        "<late>"
    );
}

#[test]
fn table_columns_come_from_the_row_shape() {
    let shapes = "ex:Table sh:path ex:rows ; sh:node ex:Row ; sh:order 7 .
        ex:Row sh:property ex:c3 , ex:c1 , ex:c2 .
        ex:c1 sh:path ex:p1 ; sh:order 1 .
        ex:c2 sh:path ex:p2 ; sh:order \"1.5\"^^xsd:decimal ; sh:group ex:G .
        ex:c3 sh:path ex:p3 ; sh:order 0 ; sh:group ex:G .
        ex:G sh:order 2 .";
    assert_eq!(
        names(&table_columns(&graph(shapes), &ex("Table"))),
        "<c1> <c3> <c2>"
    );
    assert!(table_columns(&graph(shapes), &ex("Row")).is_empty());
}
