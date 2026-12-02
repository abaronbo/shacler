"""Tests of the Python package. Run with scripts/test-python.sh, which builds
the extension into .venv and exports the W3C validate cases together with the
native engine's results."""

import json
import threading
import unittest
from pathlib import Path

import shacl_rs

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


class Api(unittest.TestCase):
    def test_report(self):
        good = shacl_rs.validate(GOOD, SHAPES)
        self.assertTrue(good.conforms)
        self.assertEqual(good.results, [])
        self.assertEqual(len(good), 0)
        self.assertIsNone(good.conformance_disallows)
        self.assertIn("sh:conforms true", good.to_turtle())

        bad = shacl_rs.validate(BAD, SHAPES)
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
        self.assertEqual(repr(bad), "<shacl_rs.Report: conforms=False, 2 results>")

    def test_compiled_shapes(self):
        shapes = shacl_rs.Shapes(SHAPES)
        self.assertEqual(len(shapes), 5)
        self.assertEqual(shapes.diagnostics(), [])
        self.assertTrue(shapes.validate(GOOD).conforms)
        self.assertFalse(shapes.validate(BAD).conforms)
        self.assertFalse(shacl_rs.validate(BAD, shapes).conforms)

    def test_options(self):
        # The address only produces a warning; with warnings allowed, sh:node passes.
        lenient = shacl_rs.validate(BAD, SHAPES, allow_severity=["warning", "info"])
        self.assertEqual(lenient.conformance_disallows, [SH + "Violation"])
        self.assertEqual(len(lenient), 1)
        same = shacl_rs.validate(BAD, SHAPES, conformance_disallows=[SH + "Violation"])
        self.assertEqual(canonical(same.to_dict()), canonical(lenient.to_dict()))

        plain = shacl_rs.validate(BAD, SHAPES, details=False, default_messages=False)
        self.assertEqual(plain.results[0]["details"], [])
        self.assertEqual(plain.results[0]["messages"], [])

        data = PREFIXES + "ex:s a ex:Student ."
        shapes = SHAPES + "ex:Student <http://www.w3.org/2000/01/rdf-schema#subClassOf> ex:Person ."
        self.assertTrue(shacl_rs.validate(data, shapes).conforms)
        self.assertFalse(shacl_rs.validate(data, shapes, subclass_of_in_shapes_graph=True).conforms)

        ntriples = "<http://ex/b> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://ex/Person> ."
        self.assertFalse(shacl_rs.validate(ntriples, SHAPES, data_format="ntriples").conforms)

    def test_errors(self):
        with self.assertRaises(shacl_rs.ParseError) as caught:
            shacl_rs.validate("not turtle", SHAPES)
        self.assertEqual(caught.exception.source, "data")
        self.assertIsInstance(caught.exception, ValueError)
        with self.assertRaises(shacl_rs.ParseError) as caught:
            shacl_rs.Shapes("not turtle")
        self.assertEqual(caught.exception.source, "shapes")

        ill_formed = PREFIXES + 'ex:S a sh:NodeShape ; sh:targetNode ex:a ; sh:minLength "x" .'
        shapes = shacl_rs.Shapes(ill_formed)
        self.assertEqual(len(shapes.diagnostics()), 1)
        self.assertFalse(shapes.diagnostics()[0]["unsupported"])
        with self.assertRaises(shacl_rs.ShaclFailure) as caught:
            shapes.validate(GOOD)
        self.assertEqual(caught.exception.kind, "illFormedShapesGraph")

        rule = PREFIXES + "ex:S a sh:NodeShape ; sh:targetNode ex:a ; sh:rule [ a sh:TripleRule ] ."
        with self.assertRaises(shacl_rs.ShaclFailure) as caught:
            shacl_rs.validate(GOOD, rule)
        self.assertEqual(caught.exception.kind, "unsupported")

        failing = PREFIXES + 'ex:S a sh:NodeShape ; sh:targetNode ex:a ; sh:sparql [ sh:select "SELECT $this (true AS ?failure) WHERE {}" ] .'
        with self.assertRaises(shacl_rs.ShaclFailure) as caught:
            shacl_rs.validate(GOOD, failing)
        self.assertEqual(caught.exception.kind, "sparql")

        with self.assertRaises(ValueError):
            shacl_rs.validate(GOOD, SHAPES, data_format="xml")
        with self.assertRaises(ValueError):
            shacl_rs.validate(GOOD, SHAPES, allow_severity=["fatal"])
        with self.assertRaises(TypeError):
            shacl_rs.validate(GOOD, 42)

    def test_sparql_constraints(self):
        shapes = PREFIXES + """
ex:NeedsCity a sh:NodeShape ; sh:targetObjectsOf ex:address ; sh:sparql ex:CityRule .
ex:CityRule sh:message "No city on {$this}" ;
  sh:select "SELECT $this WHERE { FILTER NOT EXISTS { $this <http://ex/city> ?city } }" .
"""
        self.assertTrue(shacl_rs.validate(GOOD, shapes).conforms)
        data = PREFIXES + 'ex:a ex:address [ ex:street "S" ] , [ ex:city "X" ] , ex:home .'
        report = shacl_rs.validate(data, shapes)
        self.assertEqual(len(report), 2)
        for result in report.results:
            self.assertEqual(result["sourceConstraint"], {"type": "iri", "value": "http://ex/CityRule"})
            self.assertEqual(result["sourceConstraintComponent"], SH + "SPARQLConstraintComponent")
            self.assertEqual(result["value"], result["focusNode"])
            self.assertTrue(result["messages"][0]["value"].startswith("No city on "))
        self.assertEqual(sorted(r["focusNode"]["type"] for r in report.results), ["bnode", "iri"])
        self.assertIn("sh:sourceConstraint <http://ex/CityRule>", report.to_turtle())

    def test_threads(self):
        # Validation releases the GIL and shares compiled shapes between threads.
        shapes = shacl_rs.Shapes(SHAPES)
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
                report = shacl_rs.validate(
                    Path(case["dataPath"]).read_text(),
                    Path(case["shapesPath"]).read_text(),
                    data_base_iri=case["dataBase"],
                    shapes_base_iri=case["shapesBase"],
                    conformance_disallows=case["conformanceDisallows"],
                )
                outcome = {"report": canonical(report.to_dict())}
            except shacl_rs.ShaclFailure as failure:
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
