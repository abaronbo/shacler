//! Checks on the vendored suite itself, independent of the engine: that RDF 1.2
//! parsing copes with every file, and that the report comparison is sound.

use std::path::{Path, PathBuf};

use shacl_rs::rdf::is_iri;
use shacl_rs_testsuite::compare;
use shacl_rs_testsuite::manifest::{BASE, Loader, SRL_MANIFEST, mf, parse_file, sht, srlt};
use shacl_rs_testsuite::suite_root;

fn turtle_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            turtle_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "ttl") {
            out.push(path);
        }
    }
}

#[test]
fn every_turtle_file_parses() {
    let root = suite_root();
    let mut files = Vec::new();
    turtle_files(&root, &mut files);
    assert!(files.len() > 500, "only {} Turtle files found", files.len());
    let mut errors = Vec::new();
    for file in &files {
        let rel = file
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if let Err(e) = parse_file(file, &format!("{BASE}{rel}")) {
            errors.push(e);
        }
    }
    assert!(
        errors.is_empty(),
        "{} files failed to parse:\n{}",
        errors.len(),
        errors.join("\n")
    );
}

#[test]
fn expected_reports_are_isomorphic_to_renamed_copies() {
    let mut loader = Loader::new(suite_root());
    let tests = loader.tests(&format!("{BASE}manifest.ttl")).unwrap();
    let mut checked = 0;
    let mut errors = Vec::new();
    for test in tests.iter().filter(|t| t.kind == sht::VALIDATE) {
        let Some(expected) = test.graph.object(&test.node, mf::RESULT) else {
            errors.push(format!("{}: no mf:result", test.id));
            continue;
        };
        if is_iri(&expected, sht::FAILURE) {
            continue;
        }
        checked += 1;
        if let Err(e) = compare::self_check(&test.graph, &expected) {
            errors.push(format!("{}: {e}", test.id));
        }
    }
    assert!(checked > 250, "only {checked} expected reports found");
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// The SPARQL-RL tests are loaded from a manifest of their own. Every one of
/// them has a type the runner knows and names a rule set that is there.
#[test]
fn the_sparql_rl_manifest_lists_its_tests() {
    let mut loader = Loader::new(suite_root());
    let tests = loader.tests(SRL_MANIFEST).unwrap();
    assert!(tests.len() > 360, "only {} tests found", tests.len());
    let mut ids = std::collections::HashSet::new();
    for test in &tests {
        assert!(test.id.starts_with("sparql-rl/"), "{}", test.id);
        assert!(ids.insert(&test.id), "{} is listed twice", test.id);
        let action = test.graph.object(&test.node, mf::ACTION).unwrap();
        let rule_set = match test.kind.as_str() {
            srlt::EVAL => {
                assert!(test.graph.object(&test.node, mf::RESULT).is_some());
                assert!(test.graph.object(&action, srlt::DATA).is_some());
                test.graph.object(&action, srlt::RULESET).unwrap()
            }
            srlt::POSITIVE_SYNTAX
            | srlt::NEGATIVE_SYNTAX
            | srlt::POSITIVE_WELL_FORMEDNESS
            | srlt::NEGATIVE_WELL_FORMEDNESS
            | srlt::POSITIVE_STRATIFICATION
            | srlt::NEGATIVE_STRATIFICATION => action,
            other => panic!("{}: unknown test type <{other}>", test.id),
        };
        let shacl_rs::Term::NamedNode(rule_set) = rule_set else {
            panic!("{}: the rule set is not an IRI", test.id);
        };
        loader
            .text(rule_set.as_str())
            .unwrap_or_else(|e| panic!("{}: {e}", test.id));
    }
}
