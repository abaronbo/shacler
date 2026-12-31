"""Tests of the Python package. Run with scripts/test-python.sh, which builds
the extension into .venv and exports the W3C validate cases together with the
native engine's results."""

import json
import re
import threading
import unittest
from pathlib import Path

import shacler

ROOT = Path(__file__).resolve().parents[3]
PREFIXES = "@prefix sh: <http://www.w3.org/ns/shacl#> . @prefix ex: <http://ex/> .\n"
SHAPES = PREFIXES + """
ex:Person a sh:ShapeClass ;
  sh:property [ sh:path ex:name ; sh:minCount 1 ; sh:message "A person needs a name."@en ] ;
  sh:property [ sh:path ex:address ; sh:node ex:Address ] .
ex:Address a sh:NodeShape ; sh:property [ sh:path ex:city ; sh:minCount 1 ; sh:severity sh:Warning ] .
"""
GOOD = PREFIXES + 'ex:a a ex:Person ; ex:name "A" ; ex:address [ ex:city "X" ] .'
BAD = PREFIXES + 'ex:b a ex:Person ; ex:address ex:home . ex:home ex:street "S" .'
SH = "http://www.w3.org/ns/shacl#"
RULES = PREFIXES + """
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
  sh:property [ sh:path ex:addresses ; sh:minCount 1 ] .
"""


def canonical(report):
    """The report with blank-node labels masked and results as sorted strings.
    Labels are random per parse, so two runs can only be compared this way."""

    def mask(value):
        if isinstance(value, list):
            return [mask(v) for v in value]
        if isinstance(value, dict):
            if value.get("type") == "bnode":
                return {"type": "bnode"}
            return {
                k: results(v) if k == "details" else mask(v) for k, v in sorted(value.items())
            }
        return value

    def results(items):
        return sorted(json.dumps(mask(r), sort_keys=True) for r in items)

    return {
        "conforms": report["conforms"],
        "conformanceDisallows": report["conformanceDisallows"],
        "results": results(report["results"]),
    }


SRL = """PREFIX ex: <http://ex/>
RULE { ?x ex:label ?name } WHERE { ?x ex:name ?name }
RULE { ?x ex:addresses ?n } WHERE { ?x a ex:Person GROUP BY ?x { ?x ex:address ?a } [ ?n := COUNT(*) ] }
RULE { [] ex:names ?x } WHERE { ?x ex:label ?name }"""


class Api(unittest.TestCase):
    def test_report(self):
        good = shacler.validate(GOOD, SHAPES)
        self.assertTrue(good.conforms)
        self.assertEqual(good.results, [])
        self.assertEqual(len(good), 0)
        self.assertIsNone(good.conformance_disallows)
        self.assertIn("sh:conforms true", good.to_turtle())

        bad = shacler.validate(BAD, SHAPES)
        self.assertFalse(bad.conforms)
        self.assertEqual(len(bad), 2)
        address, name = bad.results
        self.assertEqual(address["focusNode"], {"type": "iri", "value": "http://ex/b"})
        self.assertEqual(address["resultPath"], "<http://ex/address>")
        self.assertEqual(address["value"], {"type": "iri", "value": "http://ex/home"})
        self.assertEqual(address["sourceConstraintComponent"], SH + "NodeConstraintComponent")
        self.assertTrue(address["generatedMessage"])
        self.assertEqual(len(address["details"]), 1)
        self.assertEqual(address["details"][0]["severity"], SH + "Warning")
        self.assertEqual(name["messages"], [{"value": "A person needs a name.", "language": "en"}])
        self.assertIsNone(name["value"])
        self.assertEqual(json.loads(bad.to_json()), bad.to_dict())
        self.assertEqual(repr(bad), "<shacler.Report: conforms=False, 2 results>")

    def test_compiled_shapes(self):
        shapes = shacler.Shapes(SHAPES)
        self.assertEqual(len(shapes), 5)
        self.assertEqual(shapes.diagnostics(), [])
        self.assertTrue(shapes.validate(GOOD).conforms)
        self.assertFalse(shapes.validate(BAD).conforms)
        self.assertFalse(shacler.validate(BAD, shapes).conforms)

    def test_options(self):
        # The address only produces a warning; with warnings allowed, sh:node passes.
        lenient = shacler.validate(BAD, SHAPES, allow_severity=["warning", "info"])
        self.assertEqual(lenient.conformance_disallows, [SH + "Violation"])
        self.assertEqual(len(lenient), 1)
        same = shacler.validate(BAD, SHAPES, conformance_disallows=[SH + "Violation"])
        self.assertEqual(canonical(same.to_dict()), canonical(lenient.to_dict()))

        plain = shacler.validate(BAD, SHAPES, details=False, default_messages=False)
        self.assertEqual(plain.results[0]["details"], [])
        self.assertEqual(plain.results[0]["messages"], [])

        data = PREFIXES + "ex:s a ex:Student ."
        shapes = SHAPES + "ex:Student <http://www.w3.org/2000/01/rdf-schema#subClassOf> ex:Person ."
        self.assertTrue(shacler.validate(data, shapes).conforms)
        self.assertFalse(shacler.validate(data, shapes, subclass_of_in_shapes_graph=True).conforms)

        ntriples = "<http://ex/b> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://ex/Person> ."
        self.assertFalse(shacler.validate(ntriples, SHAPES, data_format="ntriples").conforms)

    def test_errors(self):
        with self.assertRaises(shacler.ParseError) as caught:
            shacler.validate("not turtle", SHAPES)
        self.assertEqual(caught.exception.source, "data")
        self.assertIsInstance(caught.exception, ValueError)
        with self.assertRaises(shacler.ParseError) as caught:
            shacler.Shapes("not turtle")
        self.assertEqual(caught.exception.source, "shapes")

        ill_formed = PREFIXES + 'ex:S a sh:NodeShape ; sh:targetNode ex:a ; sh:minLength "x" .'
        shapes = shacler.Shapes(ill_formed)
        self.assertEqual(len(shapes.diagnostics()), 1)
        self.assertFalse(shapes.diagnostics()[0]["unsupported"])
        with self.assertRaises(shacler.ShaclFailure) as caught:
            shapes.validate(GOOD)
        self.assertEqual(caught.exception.kind, "illFormedShapesGraph")

        target = PREFIXES + "ex:S a sh:NodeShape ; sh:targetNode ex:a ; sh:target [ a ex:Target ] ."
        with self.assertRaises(shacler.ShaclFailure) as caught:
            shacler.validate(GOOD, target)
        self.assertEqual(caught.exception.kind, "unsupported")

        failing = PREFIXES + 'ex:S a sh:NodeShape ; sh:targetNode ex:a ; sh:sparql [ sh:select "SELECT $this (true AS ?failure) WHERE {}" ] .'
        with self.assertRaises(shacler.ShaclFailure) as caught:
            shacler.validate(GOOD, failing)
        self.assertEqual(caught.exception.kind, "sparql")

        with self.assertRaises(ValueError):
            shacler.validate(GOOD, SHAPES, data_format="xml")
        with self.assertRaises(ValueError):
            shacler.validate(GOOD, SHAPES, allow_severity=["fatal"])
        with self.assertRaises(TypeError):
            shacler.validate(GOOD, 42)

    def test_sparql_constraints(self):
        shapes = PREFIXES + """
ex:NeedsCity a sh:NodeShape ; sh:targetObjectsOf ex:address ; sh:sparql ex:CityRule .
ex:CityRule sh:message "No city on {$this}" ;
  sh:select "SELECT $this WHERE { FILTER NOT EXISTS { $this <http://ex/city> ?city } }" .
"""
        self.assertTrue(shacler.validate(GOOD, shapes).conforms)
        data = PREFIXES + 'ex:a ex:address [ ex:street "S" ] , [ ex:city "X" ] , ex:home .'
        report = shacler.validate(data, shapes)
        self.assertEqual(len(report), 2)
        for result in report.results:
            self.assertEqual(result["sourceConstraint"], {"type": "iri", "value": "http://ex/CityRule"})
            self.assertEqual(result["sourceConstraintComponent"], SH + "SPARQLConstraintComponent")
            self.assertEqual(result["value"], result["focusNode"])
            self.assertTrue(result["messages"][0]["value"].startswith("No city on "))
        self.assertEqual(sorted(r["focusNode"]["type"] for r in report.results), ["bnode", "iri"])
        self.assertIn("sh:sourceConstraint <http://ex/CityRule>", report.to_turtle())

    def test_infer(self):
        inferred = shacler.infer(GOOD, RULES)
        integer = "http://www.w3.org/2001/XMLSchema#integer"
        count = {
            "subject": {"type": "iri", "value": "http://ex/a"},
            "predicate": {"type": "iri", "value": "http://ex/addresses"},
            "object": {"type": "literal", "value": "1", "datatype": integer},
        }
        self.assertEqual(len(inferred["triples"]), 3)
        self.assertIn(count, inferred["triples"])
        self.assertEqual(len([t for t in inferred["triples"] if t["subject"]["type"] == "bnode"]), 1)
        self.assertIn("<http://ex/a> <http://ex/addresses> 1 ", inferred["turtle"])

        # One rule set, with compiled shapes, on N-Triples.
        shapes = shacler.Shapes(RULES)
        only = shapes.infer(GOOD, rule_sets=["http://ex/Counting"])
        self.assertEqual(only["triples"], [count])
        self.assertEqual(shacler.infer(GOOD, shapes, rule_sets=["http://ex/Counting"])["triples"], [count])
        ntriples = "<http://ex/b> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://ex/Person> ."
        zero = shapes.infer(ntriples, data_format="ntriples")["triples"]
        self.assertEqual(len(zero), 1)
        self.assertEqual(zero[0]["object"]["value"], "0")

    def test_entailment(self):
        # Without entailment, ex:addresses is not there to be checked.
        self.assertFalse(shacler.validate(GOOD, RULES).conforms)
        self.assertTrue(shacler.validate(GOOD, RULES + " ex: sh:entailment ex:Counting .").conforms)
        self.assertTrue(shacler.validate(BAD, RULES + " ex: sh:entailment sh:RulesEntailment .").conforms)

    def test_rule_failures(self):
        unknown = PREFIXES + "ex:S a sh:NodeShape ; sh:targetClass ex:Person ; sh:rule [ a ex:ScriptRule ] ."
        with self.assertRaises(shacler.ShaclFailure) as caught:
            shacler.infer(GOOD, unknown)
        self.assertEqual(caught.exception.kind, "rule")
        with self.assertRaises(shacler.ShaclFailure) as caught:
            shacler.validate(GOOD, unknown + " ex: sh:entailment sh:RulesEntailment .")
        self.assertEqual(caught.exception.kind, "rule")

        endless = PREFIXES + """ex:R a sh:SPARQLRule ;
            sh:construct "CONSTRUCT { [] <http://ex/about> ?s } WHERE { ?s a <http://ex/Person> }" ."""
        for call in (
            lambda: shacler.infer(GOOD, endless, max_rule_iterations=3),
            lambda: shacler.infer(GOOD, endless, max_inferred_triples=5),
            lambda: shacler.validate(
                GOOD, endless + " ex: sh:entailment sh:RulesEntailment .", max_rule_iterations=3
            ),
        ):
            with self.assertRaises(shacler.ShaclFailure) as caught:
                call()
            self.assertEqual(caught.exception.kind, "resourceLimit")
        with self.assertRaises(shacler.ShaclFailure) as caught:
            shacler.infer(GOOD, RULES, rule_sets=["http://ex/Check"])
        self.assertEqual(caught.exception.kind, "illFormedShapesGraph")

        with self.assertRaises(shacler.ParseError) as caught:
            shacler.infer("not turtle", RULES)
        self.assertEqual(caught.exception.source, "data")
        with self.assertRaises(shacler.ParseError) as caught:
            shacler.infer(GOOD, "not turtle")
        self.assertEqual(caught.exception.source, "shapes")
        with self.assertRaises(ValueError):
            shacler.infer(GOOD, RULES, rule_sets=["not an iri"])
        with self.assertRaises(ValueError):
            shacler.infer(GOOD, RULES, max_rule_iterations=0)
        with self.assertRaises(TypeError):
            shacler.infer(GOOD, 42)

    def test_sparql_rl(self):
        inferred = shacler.infer_rules(GOOD, SRL)
        count = {
            "subject": {"type": "iri", "value": "http://ex/a"},
            "predicate": {"type": "iri", "value": "http://ex/addresses"},
            "object": {
                "type": "literal",
                "value": "1",
                "datatype": "http://www.w3.org/2001/XMLSchema#integer",
            },
        }
        self.assertEqual(len(inferred["triples"]), 3)
        self.assertIn(count, inferred["triples"])
        self.assertEqual(len([t for t in inferred["triples"] if t["subject"]["type"] == "bnode"]), 1)
        # The Turtle uses the prefixes of the rule set.
        self.assertIn("ex:a ex:addresses 1 ", inferred["turtle"])

        # Parsed once, evaluated on N-Triples, with a base IRI for the rules.
        rules = shacler.RuleSet("RULE { ?s <kind> <Thing> } WHERE { ?s ?p ?o }", base_iri="http://ex/")
        self.assertEqual(len(rules), 1)
        self.assertEqual(repr(rules), "<shacler.RuleSet: 1 rules>")
        found = rules.infer('<http://ex/b> <http://ex/p> "x" .', data_format="ntriples")["triples"]
        self.assertEqual([t["object"]["value"] for t in found], ["http://ex/Thing"])
        self.assertEqual(shacler.infer_rules(GOOD, rules)["triples"][0]["predicate"]["value"], "http://ex/kind")
        data_block = shacler.infer_rules(GOOD, "DATA { <s> <p> <o> }", rules_base_iri="http://ex/")
        self.assertEqual(len(data_block["triples"]), 1)

    def test_sparql_rl_errors(self):
        with self.assertRaises(shacler.ParseError) as caught:
            shacler.RuleSet("PREFIX ex: <http://ex/>\nRULE { ?s ex:p } WHERE { }")
        self.assertEqual(caught.exception.source, "rules")
        self.assertIn("line 2, column 16", str(caught.exception))

        prefix = "PREFIX ex: <http://ex/> "
        for document, kind in (
            (prefix + "RULE { ?s ex:p ?o } WHERE { ?s ex:q 1 }", "rule"),
            (prefix + "RULE { ?s ex:p 1 } WHERE { ?s ex:q 1 NOT { ?s ex:p 1 } }", "rule"),
            (prefix + "IMPORTS <http://ex/other>", "unsupported"),
            (prefix + "RULE { ?s ex:p ?x } WHERE { ?s ex:name ?n SET(?x := ex:f(?n)) }", "unsupported"),
        ):
            with self.assertRaises(shacler.ShaclFailure) as caught:
                shacler.infer_rules(GOOD, document)
            self.assertEqual(caught.exception.kind, kind, document)

        with self.assertRaises(shacler.ShaclFailure) as caught:
            shacler.infer_rules(GOOD, SRL, max_inferred_triples=2)
        self.assertEqual(caught.exception.kind, "resourceLimit")
        with self.assertRaises(shacler.ParseError) as caught:
            shacler.infer_rules("not turtle", SRL)
        self.assertEqual(caught.exception.source, "data")
        with self.assertRaises(ValueError):
            shacler.infer_rules(GOOD, SRL, max_inferred_triples=0)
        with self.assertRaises(TypeError):
            shacler.infer_rules(GOOD, 42)

    def test_threads(self):
        # Validation releases the GIL and shares compiled shapes between threads.
        shapes = shacler.Shapes(SHAPES)
        outcomes = []
        threads = [
            threading.Thread(target=lambda: outcomes.append(shapes.validate(BAD).conforms))
            for _ in range(8)
        ]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(outcomes, [False] * 8)


FORMATS = ["turtle", "ntriples", "trig", "jsonld", "rdfxml"]

# The same two triples in every syntax.
SAMPLES = {
    "turtle": '@prefix ex: <http://ex/> . ex:b a ex:Person ; ex:name "B"@en .',
    "ntriples": '<http://ex/b> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://ex/Person> .\n'
    '<http://ex/b> <http://ex/name> "B"@en .',
    "trig": '@prefix ex: <http://ex/> . ex:g { ex:b a ex:Person } ex:b ex:name "B"@en .',
    "jsonld": '{"@context": {"@vocab": "http://ex/"}, "@id": "http://ex/b", "@type": "Person",'
    ' "name": {"@value": "B", "@language": "en"}}',
    "rdfxml": '<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="http://ex/">'
    '<ex:Person rdf:about="http://ex/b"><ex:name xml:lang="en">B</ex:name></ex:Person></rdf:RDF>',
}


def unlabelled(text):
    """Blank-node labels of shapes and inferred triples are random per run."""
    return re.sub(r"_:[0-9a-f]{20,}", "_:b", text)


class Formats(unittest.TestCase):
    def test_check_syntax(self):
        for fmt in FORMATS:
            self.assertEqual(shacler.check_syntax(SAMPLES[fmt], fmt), {"triples": 2}, fmt)
            self.assertEqual(shacler.check_syntax(SAMPLES[fmt], format=fmt), {"triples": 2}, fmt)
        self.assertEqual(shacler.check_syntax(SAMPLES["turtle"]), {"triples": 2})
        self.assertEqual(shacler.check_syntax(SAMPLES["turtle"], None, None), {"triples": 2})
        self.assertEqual(shacler.check_syntax("", "turtle"), {"triples": 0})
        self.assertEqual(shacler.check_syntax("<a> <p> <o> .", base_iri="http://ex/"), {"triples": 1})
        self.assertEqual(
            shacler.check_syntax('{"@id": "a", "http://ex/p": 1}', "jsonld", "http://ex/"),
            {"triples": 1},
        )

    def test_check_syntax_errors(self):
        for fmt in FORMATS:
            with self.assertRaises(shacler.ParseError, msg=fmt) as caught:
                shacler.check_syntax("<<< not rdf", fmt)
            self.assertIsNone(caught.exception.source, fmt)
            self.assertIsInstance(caught.exception, ValueError)
        with self.assertRaises(ValueError) as caught:
            shacler.check_syntax("", "xml")
        for fmt in FORMATS:
            self.assertIn(fmt, str(caught.exception))

    def test_jsonld_never_loads_a_remote_context(self):
        remote = '{"@context": "http://example.invalid/context.jsonld", "@id": "http://ex/a", "name": "A"}'
        with self.assertRaises(shacler.ParseError):
            shacler.check_syntax(remote, "jsonld")
        with self.assertRaises(shacler.ParseError) as caught:
            shacler.validate(remote, SHAPES, data_format="jsonld")
        self.assertEqual(caught.exception.source, "data")
        with self.assertRaises(shacler.ParseError) as caught:
            shacler.Shapes(remote, format="jsonld")
        self.assertEqual(caught.exception.source, "shapes")

    def test_every_input_format(self):
        shapes = PREFIXES + "ex:S a sh:NodeShape ; sh:targetClass ex:Person ; sh:property [ sh:path ex:name ; sh:minCount 2 ] ."
        reference = shacler.infer_rules(SAMPLES["turtle"], SRL)
        for fmt in FORMATS:
            report = shacler.validate(SAMPLES[fmt], shapes, data_format=fmt)
            self.assertFalse(report.conforms, fmt)
            self.assertEqual(len(report), 1, fmt)
            self.assertEqual(report.results[0]["focusNode"]["value"], "http://ex/b", fmt)
            self.assertEqual(len(shacler.infer(SAMPLES[fmt], RULES, data_format=fmt)["triples"]), 3, fmt)
            self.assertEqual(
                len(shacler.infer_rules(SAMPLES[fmt], SRL, data_format=fmt)["triples"]),
                len(reference["triples"]),
                fmt,
            )
            self.assertEqual(len(shacler.Shapes(SAMPLES[fmt], format=fmt)), 0, fmt)
        jsonld = """{"@context": {"sh": "http://www.w3.org/ns/shacl#", "ex": "http://ex/"},
            "@id": "ex:S", "@type": "sh:NodeShape", "sh:targetClass": {"@id": "ex:Person"},
            "sh:property": {"sh:path": {"@id": "ex:name"}, "sh:minCount": 2}}"""
        report = shacler.validate(SAMPLES["turtle"], jsonld, shapes_format="jsonld")
        self.assertEqual(len(report), 1)

    def test_report_output_and_text(self):
        bad = shacler.validate(BAD, SHAPES)
        self.assertEqual(bad.output, bad.to_turtle())
        self.assertTrue(bad.to_text().startswith("Conforms: false (2 results)\n"))
        self.assertIn("Violation at <http://ex/b>", bad.to_text())
        self.assertIn("because:", bad.to_text())
        self.assertTrue(shacler.validate(GOOD, SHAPES).to_text().startswith("Conforms: true (0 results)\n"))

        shapes = shacler.Shapes(SHAPES)
        reference = shacler.check_syntax(bad.to_turtle())["triples"]
        for fmt in FORMATS:
            for report in (
                shacler.validate(BAD, SHAPES, output_format=fmt),
                shapes.validate(BAD, output_format=fmt),
            ):
                self.assertEqual(unlabelled(report.to_turtle()), unlabelled(bad.to_turtle()), fmt)
                self.assertEqual(unlabelled(report.to_text()), unlabelled(bad.to_text()), fmt)
                self.assertEqual(shacler.check_syntax(report.output, fmt)["triples"], reference, fmt)
        self.assertIn('"@context"', shapes.validate(BAD, output_format="jsonld").output)
        self.assertIn("<rdf:RDF", shapes.validate(BAD, output_format="rdfxml").output)
        with self.assertRaises(ValueError):
            shacler.validate(BAD, SHAPES, output_format="xml")

    def test_inferred_output(self):
        plain = shacler.infer(GOOD, RULES)
        self.assertEqual(plain["output"], plain["turtle"])
        plain_rules = shacler.infer_rules(GOOD, SRL)
        self.assertEqual(plain_rules["output"], plain_rules["turtle"])
        shapes = shacler.Shapes(RULES)
        rules = shacler.RuleSet(SRL)
        for fmt in FORMATS:
            for inferred, ref in (
                (shacler.infer(GOOD, RULES, output_format=fmt), plain),
                (shapes.infer(GOOD, output_format=fmt), plain),
                (shacler.infer_rules(GOOD, SRL, output_format=fmt), plain_rules),
                (rules.infer(GOOD, output_format=fmt), plain_rules),
            ):
                self.assertEqual(unlabelled(inferred["turtle"]), unlabelled(ref["turtle"]), fmt)
                self.assertEqual(len(inferred["triples"]), len(ref["triples"]), fmt)
                self.assertEqual(
                    shacler.check_syntax(inferred["output"], fmt)["triples"], len(ref["triples"]), fmt
                )
        self.assertIn("@prefix ex: <http://ex/>", shacler.infer_rules(GOOD, SRL, output_format="trig")["output"])
        with self.assertRaises(ValueError):
            shacler.infer(GOOD, RULES, output_format="xml")
        with self.assertRaises(ValueError):
            shacler.infer_rules(GOOD, SRL, output_format="xml")

    def test_a_result_jsonld_cannot_hold_is_an_error(self):
        shapes = PREFIXES + "ex:S a sh:NodeShape ; sh:targetNode ex:a ; sh:property [ sh:path ex:p ; sh:datatype <http://www.w3.org/2001/XMLSchema#string> ] ."
        data = PREFIXES + "ex:a ex:p <<( ex:x ex:y ex:z )>> ."
        report = shacler.validate(data, shapes, output_format="rdfxml")
        self.assertEqual(report.results[0]["value"]["type"], "triple")
        with self.assertRaises(shacler.ShaclFailure) as caught:
            shacler.validate(data, shapes, output_format="jsonld")
        self.assertEqual(caught.exception.kind, "unsupported")
        self.assertIn("jsonld", str(caught.exception))


class W3CSuite(unittest.TestCase):
    def test_every_validate_case_matches_the_native_engine(self):
        path = ROOT / "target" / "validate-cases.json"
        if not path.exists():
            self.fail("target/validate-cases.json is missing: run scripts/test-python.sh")
        cases = json.loads(path.read_text())
        self.assertGreater(len(cases), 250)
        mismatches = []
        passing = 0
        for case in cases:
            try:
                report = shacler.validate(
                    Path(case["dataPath"]).read_text(),
                    Path(case["shapesPath"]).read_text(),
                    data_base_iri=case["dataBase"],
                    shapes_base_iri=case["shapesBase"],
                    conformance_disallows=case["conformanceDisallows"],
                )
                outcome = {"report": canonical(report.to_dict())}
            except shacler.ShaclFailure as failure:
                outcome = {"failure": failure.kind}
            native = case["native"]
            expected = {"report": canonical(native["report"])} if "report" in native else native
            if outcome != expected:
                mismatches.append(case["id"])
            elif case["w3c"] == "pass":
                passing += 1
        print(f"\n{len(cases)} cases; {passing} of the cases that pass the W3C comparison natively match")
        self.assertEqual(mismatches, [])
        self.assertGreaterEqual(passing, 174)


if __name__ == "__main__":
    unittest.main()
