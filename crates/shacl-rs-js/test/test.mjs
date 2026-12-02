// Tests of the WebAssembly package, run with Node's built-in test runner:
//
//   scripts/test-js.sh
//
// which builds the package into pkg-node/, exports the W3C validate cases
// with the native engine's results, and runs this file.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "../../..");
const shacl = createRequire(import.meta.url)(join(here, "../pkg-node/shacl_rs_js.js"));

const PREFIXES = `@prefix sh: <http://www.w3.org/ns/shacl#> . @prefix ex: <http://ex/> .\n`;
const SHAPES = `${PREFIXES}
ex:Person a sh:ShapeClass ;
  sh:property [ sh:path ex:name ; sh:minCount 1 ; sh:message "A person needs a name."@en ] ;
  sh:property [ sh:path ex:address ; sh:node ex:Address ] .
ex:Address a sh:NodeShape ; sh:property [ sh:path ex:city ; sh:minCount 1 ; sh:severity sh:Warning ] .`;
const GOOD = `${PREFIXES} ex:a a ex:Person ; ex:name "A" ; ex:address [ ex:city "X" ] .`;
const BAD = `${PREFIXES} ex:b a ex:Person ; ex:address ex:home . ex:home ex:street "S" .`;

test("validate returns a plain report object", () => {
  const good = shacl.validate(GOOD, SHAPES);
  assert.equal(good.conforms, true);
  assert.deepEqual(good.results, []);
  assert.equal(good.conformanceDisallows, null);
  assert.match(good.turtle, /sh:conforms true/);

  const bad = shacl.validate(BAD, SHAPES);
  assert.equal(bad.conforms, false);
  assert.equal(bad.results.length, 2);
  const [address, name] = bad.results;
  assert.deepEqual(address.focusNode, { type: "iri", value: "http://ex/b" });
  assert.equal(address.resultPath, "<http://ex/address>");
  assert.deepEqual(address.value, { type: "iri", value: "http://ex/home" });
  assert.equal(address.sourceConstraintComponent, "http://www.w3.org/ns/shacl#NodeConstraintComponent");
  assert.equal(address.generatedMessage, true);
  assert.equal(address.details.length, 1);
  assert.equal(address.details[0].severity, "http://www.w3.org/ns/shacl#Warning");
  assert.deepEqual(name.messages, [{ value: "A person needs a name.", language: "en" }]);
  assert.equal(name.generatedMessage, false);
  assert.equal(name.value, null);
  // The object survives structured cloning, so it can cross a worker boundary.
  assert.deepEqual(structuredClone(bad), bad);
});

test("Shapes compiles once and validates many times", () => {
  const shapes = new shacl.Shapes(SHAPES);
  assert.equal(shapes.size, 5);
  assert.deepEqual(shapes.diagnostics(), []);
  assert.equal(shapes.validate(GOOD).conforms, true);
  assert.equal(shapes.validate(BAD).conforms, false);
  assert.equal(shapes.validate(GOOD, null).conforms, true);
  shapes.free();
});

test("options change the outcome", () => {
  // The address only produces a warning; with warnings allowed, sh:node passes.
  const lenient = shacl.validate(BAD, SHAPES, { allowSeverity: ["warning", "info"] });
  assert.deepEqual(lenient.conformanceDisallows, ["http://www.w3.org/ns/shacl#Violation"]);
  assert.equal(lenient.results.length, 1);
  const same = shacl.validate(BAD, SHAPES, {
    conformanceDisallows: ["http://www.w3.org/ns/shacl#Violation"],
  });
  // Blank-node labels differ between two parses, so compare the masked form.
  assert.deepEqual(canonical(same), canonical(lenient));

  const plain = shacl.validate(BAD, SHAPES, { details: false, defaultMessages: false });
  assert.deepEqual(plain.results[0].details, []);
  assert.deepEqual(plain.results[0].messages, []);

  const data = `${PREFIXES} ex:s a ex:Student .`;
  const shapes = `${SHAPES} ex:Student <http://www.w3.org/2000/01/rdf-schema#subClassOf> ex:Person .`;
  assert.equal(shacl.validate(data, shapes).conforms, true);
  assert.equal(shacl.validate(data, shapes, { subclassOfInShapesGraph: true }).conforms, false);

  const ntriples = `<http://ex/b> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://ex/Person> .`;
  assert.equal(shacl.validate(ntriples, SHAPES, { dataFormat: "ntriples" }).conforms, false);
});

test("errors are typed", () => {
  const thrown = (fn) => {
    try {
      fn();
    } catch (e) {
      return e;
    }
    assert.fail("expected an error");
  };
  const syntax = thrown(() => shacl.validate("not turtle", SHAPES));
  assert.equal(syntax.name, "ShaclParseError");
  assert.equal(syntax.kind, "parse");
  assert.equal(syntax.source, "data");
  assert.equal(thrown(() => new shacl.Shapes("not turtle")).source, "shapes");

  const illFormed = `${PREFIXES} ex:S a sh:NodeShape ; sh:targetNode ex:a ; sh:minLength "x" .`;
  const shapes = new shacl.Shapes(illFormed);
  assert.equal(shapes.diagnostics().length, 1);
  assert.equal(shapes.diagnostics()[0].unsupported, false);
  const failure = thrown(() => shapes.validate(GOOD));
  assert.equal(failure.name, "ShaclFailure");
  assert.equal(failure.kind, "illFormedShapesGraph");

  const target = `${PREFIXES} ex:S a sh:NodeShape ; sh:targetNode ex:a ; sh:target [ a ex:Target ] .`;
  assert.equal(thrown(() => shacl.validate(GOOD, target)).kind, "unsupported");

  const failing = `${PREFIXES} ex:S a sh:NodeShape ; sh:targetNode ex:a ; sh:sparql [ sh:select "SELECT $this (true AS ?failure) WHERE {}" ] .`;
  assert.equal(thrown(() => shacl.validate(GOOD, failing)).kind, "sparql");

  assert.ok(thrown(() => shacl.validate(GOOD, SHAPES, { dataFormat: "xml" })) instanceof TypeError);
  assert.ok(thrown(() => shacl.validate(GOOD, SHAPES, { details: "yes" })) instanceof TypeError);
  assert.ok(thrown(() => shacl.validate(GOOD, SHAPES, { allowSeverity: ["fatal"] })) instanceof TypeError);
});

test("SPARQL constraints run, with blank focus nodes and the clock", () => {
  const shapes = `${PREFIXES}
ex:NeedsCity a sh:NodeShape ; sh:targetObjectsOf ex:address ; sh:sparql ex:CityRule .
ex:CityRule sh:message "No city on {$this} (checked in {?year})" ;
  sh:select """SELECT $this ?year WHERE {
    FILTER NOT EXISTS { $this <http://ex/city> ?city }
    BIND (YEAR(NOW()) AS ?year)
  }""" .`;
  assert.equal(shacl.validate(GOOD, shapes).conforms, true);
  const data = `${PREFIXES} ex:a ex:address [ ex:street "S" ] , [ ex:city "X" ] , ex:home .`;
  const report = shacl.validate(data, shapes);
  assert.equal(report.results.length, 2);
  for (const result of report.results) {
    assert.deepEqual(result.sourceConstraint, { type: "iri", value: "http://ex/CityRule" });
    assert.equal(result.sourceConstraintComponent, "http://www.w3.org/ns/shacl#SPARQLConstraintComponent");
    assert.deepEqual(result.value, result.focusNode);
    assert.match(result.messages[0].value, /^No city on .+ \(checked in 2\d{3}\)$/);
  }
  assert.deepEqual(report.results.map((r) => r.focusNode.type).sort(), ["bnode", "iri"]);
  assert.match(report.turtle, /sh:sourceConstraint <http:\/\/ex\/CityRule>/);
});

const RULES = `${PREFIXES}
@prefix shnex: <http://www.w3.org/ns/shacl-node-expr#> .
ex: a sh:ShapesGraph ; sh:declare [ sh:prefix "ex" ; sh:namespace "http://ex/" ] .
ex:PersonRules a sh:NodeShape ; sh:targetClass ex:Person ; sh:rule ex:Count, ex:Named .
ex:Count a sh:TripleRule ; sh:predicate ex:addresses ;
  sh:object [ shnex:count [ shnex:pathValues ex:address ] ] .
ex:Named a sh:SPARQLRule ;
  sh:construct "CONSTRUCT { $this ex:label ?name . [] ex:names $this } WHERE { $this ex:name ?name }" ;
  sh:runOnce true .
ex:Counting a sh:RuleSet ; sh:hasRule ex:Count .
ex:Check a sh:NodeShape ; sh:targetClass ex:Person ;
  sh:property [ sh:path ex:addresses ; sh:minCount 1 ] .`;

test("infer returns the triples that rules produce", () => {
  const inferred = shacl.infer(GOOD, RULES);
  const integer = "http://www.w3.org/2001/XMLSchema#integer";
  const count = {
    subject: { type: "iri", value: "http://ex/a" },
    predicate: { type: "iri", value: "http://ex/addresses" },
    object: { type: "literal", value: "1", datatype: integer },
  };
  assert.equal(inferred.triples.length, 3);
  assert.deepEqual(inferred.triples.find((t) => t.predicate.value === "http://ex/addresses"), count);
  assert.equal(inferred.triples.filter((t) => t.subject.type === "bnode").length, 1);
  assert.match(inferred.turtle, /<http:\/\/ex\/a> <http:\/\/ex\/addresses> 1 /);

  // One rule set, with compiled shapes, on N-Triples.
  const shapes = new shacl.Shapes(RULES);
  const only = shapes.infer(GOOD, { ruleSets: ["http://ex/Counting"] });
  assert.deepEqual(only.triples, [count]);
  const ntriples = `<http://ex/b> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://ex/Person> .`;
  const zero = shapes.infer(ntriples, { dataFormat: "ntriples" }).triples;
  assert.equal(zero.length, 1);
  assert.equal(zero[0].object.value, "0");
  shapes.free();
});

test("validation runs the rules a shapes graph asks for", () => {
  // Without entailment, ex:addresses is not there to be checked.
  assert.equal(shacl.validate(GOOD, RULES).conforms, false);
  const entailed = `${RULES} ex: sh:entailment ex:Counting .`;
  assert.equal(shacl.validate(GOOD, entailed).conforms, true);
  assert.equal(shacl.validate(BAD, `${RULES} ex: sh:entailment sh:RulesEntailment .`).conforms, true);
});

test("rule failures and limits are typed", () => {
  const thrown = (fn) => {
    try {
      fn();
    } catch (e) {
      return e;
    }
    assert.fail("expected an error");
  };
  const unknown = `${PREFIXES} ex:S a sh:NodeShape ; sh:targetClass ex:Person ; sh:rule [ a ex:ScriptRule ] .`;
  const failure = thrown(() => shacl.infer(GOOD, unknown));
  assert.equal(failure.name, "ShaclFailure");
  assert.equal(failure.kind, "rule");
  assert.equal(thrown(() => shacl.validate(GOOD, `${unknown} ex: sh:entailment sh:RulesEntailment .`)).kind, "rule");

  const endless = `${PREFIXES} ex:R a sh:SPARQLRule ;
    sh:construct "CONSTRUCT { [] <http://ex/about> ?s } WHERE { ?s a <http://ex/Person> }" .`;
  assert.equal(thrown(() => shacl.infer(GOOD, endless, { maxRuleIterations: 3 })).kind, "resourceLimit");
  assert.equal(thrown(() => shacl.infer(GOOD, endless, { maxInferredTriples: 5 })).kind, "resourceLimit");
  assert.equal(
    thrown(() => shacl.validate(GOOD, `${endless} ex: sh:entailment sh:RulesEntailment .`, { maxRuleIterations: 3 })).kind,
    "resourceLimit",
  );
  assert.equal(thrown(() => shacl.infer(GOOD, RULES, { ruleSets: ["http://ex/Check"] })).kind, "illFormedShapesGraph");
  assert.equal(thrown(() => shacl.infer("not turtle", RULES)).source, "data");
  assert.equal(thrown(() => shacl.infer(GOOD, "not turtle")).source, "shapes");
  assert.ok(thrown(() => shacl.infer(GOOD, RULES, { ruleSets: "http://ex/Counting" })) instanceof TypeError);
  assert.ok(thrown(() => shacl.infer(GOOD, RULES, { ruleSets: ["not an iri"] })) instanceof TypeError);
  assert.ok(thrown(() => shacl.infer(GOOD, RULES, { maxRuleIterations: 0 })) instanceof TypeError);
});

const SRL = `PREFIX ex: <http://ex/>
RULE { ?x ex:label ?name } WHERE { ?x ex:name ?name }
RULE { ?x ex:addresses ?n } WHERE { ?x a ex:Person GROUP BY ?x { ?x ex:address ?a } [ ?n := COUNT(*) ] }
RULE { [] ex:names ?x } WHERE { ?x ex:label ?name }`;

test("a SPARQL-RL rule set infers triples", () => {
  const inferred = shacl.inferRules(GOOD, SRL);
  const integer = "http://www.w3.org/2001/XMLSchema#integer";
  const count = {
    subject: { type: "iri", value: "http://ex/a" },
    predicate: { type: "iri", value: "http://ex/addresses" },
    object: { type: "literal", value: "1", datatype: integer },
  };
  assert.equal(inferred.triples.length, 3);
  assert.deepEqual(inferred.triples.find((t) => t.predicate.value === "http://ex/addresses"), count);
  assert.equal(inferred.triples.filter((t) => t.subject.type === "bnode").length, 1);
  // The Turtle uses the prefixes of the rule set.
  assert.match(inferred.turtle, /ex:a ex:addresses 1 /);

  // Parsed once, evaluated on N-Triples, with a base IRI for the rules.
  const rules = new shacl.RuleSet(`RULE { ?s <kind> <Thing> } WHERE { ?s ?p ?o }`, { baseIri: "http://ex/" });
  assert.equal(rules.size, 1);
  const found = rules.infer(`<http://ex/b> <http://ex/p> "x" .`, { dataFormat: "ntriples" }).triples;
  assert.equal(found.length, 1);
  assert.equal(found[0].object.value, "http://ex/Thing");
  rules.free();
  assert.equal(shacl.inferRules(GOOD, "DATA { <s> <p> <o> }", { rulesBaseIri: "http://ex/" }).triples.length, 1);
});

test("SPARQL-RL errors are typed", () => {
  const thrown = (fn) => {
    try {
      fn();
    } catch (e) {
      return e;
    }
    assert.fail("expected an error");
  };
  const syntax = thrown(() => new shacl.RuleSet("PREFIX ex: <http://ex/>\nRULE { ?s ex:p } WHERE { }"));
  assert.equal(syntax.name, "ShaclParseError");
  assert.equal(syntax.kind, "parse");
  assert.equal(syntax.source, "rules");
  assert.match(syntax.message, /line 2, column 16/);

  const prefix = "PREFIX ex: <http://ex/> ";
  const illFormed = thrown(() => shacl.inferRules(GOOD, `${prefix} RULE { ?s ex:p ?o } WHERE { ?s ex:q 1 }`));
  assert.equal(illFormed.name, "ShaclFailure");
  assert.equal(illFormed.kind, "rule");
  const unstratified = `${prefix} RULE { ?s ex:p 1 } WHERE { ?s ex:q 1 NOT { ?s ex:p 1 } }`;
  assert.equal(thrown(() => new shacl.RuleSet(unstratified)).kind, "rule");
  assert.equal(thrown(() => new shacl.RuleSet(`${prefix} IMPORTS <http://ex/other>`)).kind, "unsupported");
  const unknown = `${prefix} RULE { ?s ex:p ?x } WHERE { ?s ex:name ?n SET(?x := ex:f(?n)) }`;
  assert.equal(thrown(() => shacl.inferRules(GOOD, unknown)).kind, "unsupported");

  assert.equal(thrown(() => shacl.inferRules(GOOD, SRL, { maxInferredTriples: 2 })).kind, "resourceLimit");
  assert.equal(thrown(() => shacl.inferRules("not turtle", SRL)).source, "data");
  assert.ok(thrown(() => shacl.inferRules(GOOD, SRL, { maxInferredTriples: 0 })) instanceof TypeError);
  assert.ok(thrown(() => new shacl.RuleSet(SRL, { baseIri: 1 })) instanceof TypeError);
});

// Blank-node labels are random per parse, so they are masked before
// comparing, and results are compared as multisets.
function canonical(report) {
  const mask = (value) => {
    if (Array.isArray(value)) return value.map(mask);
    if (value && typeof value === "object") {
      if (value.type === "bnode") return { type: "bnode" };
      const copy = {};
      for (const key of Object.keys(value).sort()) {
        copy[key] = key === "details" ? results(value[key]) : mask(value[key]);
      }
      return copy;
    }
    return value;
  };
  const results = (list) => list.map((r) => JSON.stringify(mask(r))).sort();
  return {
    conforms: report.conforms,
    conformanceDisallows: report.conformanceDisallows,
    results: results(report.results),
  };
}

test("every W3C validate case gives the same result as the native engine", () => {
  let cases;
  try {
    cases = JSON.parse(readFileSync(join(root, "target/validate-cases.json"), "utf8"));
  } catch {
    assert.fail("target/validate-cases.json is missing: run scripts/test-js.sh");
  }
  assert.ok(cases.length > 250, `only ${cases.length} cases`);
  const mismatches = [];
  let reports = 0;
  let failures = 0;
  let passing = 0;
  for (const c of cases) {
    let outcome;
    try {
      const report = shacl.validate(
        readFileSync(c.dataPath, "utf8"),
        readFileSync(c.shapesPath, "utf8"),
        {
          dataBaseIri: c.dataBase,
          shapesBaseIri: c.shapesBase,
          conformanceDisallows: c.conformanceDisallows ?? undefined,
        },
      );
      outcome = { report: canonical(report) };
      reports += 1;
    } catch (e) {
      outcome = { failure: e.kind };
      failures += 1;
    }
    const expected = c.native.report ? { report: canonical(c.native.report) } : c.native;
    if (JSON.stringify(outcome) !== JSON.stringify(expected)) mismatches.push(c.id);
    else if (c.w3c === "pass") passing += 1;
  }
  console.log(
    `${cases.length} cases: ${reports} reports, ${failures} failures; ` +
      `${passing} of the cases that pass the W3C comparison natively match`,
  );
  assert.deepEqual(mismatches, []);
  assert.ok(passing >= 174, `only ${passing} W3C-passing cases matched`);
});
