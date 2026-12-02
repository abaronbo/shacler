# shacl-rs for Python

Python bindings for [shacl-rs](../../README.md), a SHACL 1.2 validator written in Rust.

```python
import shacl_rs

report = shacl_rs.validate(data_turtle, shapes_turtle)
print(report.conforms)
for result in report.results:
    print(result["focusNode"]["value"], result["messages"][0]["value"])
print(report.to_turtle())
```

To validate several data graphs against the same shapes, compile them once:

```python
shapes = shacl_rs.Shapes(shapes_turtle)
for text in documents:
    report = shapes.validate(text)
```

The inference rules of a shapes graph are executed with `infer`, which returns
the triples they infer:

```python
inferred = shacl_rs.infer(data_turtle, shapes_turtle)
for triple in inferred["triples"]:
    print(triple["subject"]["value"], triple["predicate"]["value"], triple["object"]["value"])
print(inferred["turtle"])
```

Rules written in SPARQL-RL are evaluated with `infer_rules`, which returns the
same kind of result:

```python
rules = """PREFIX : <http://example.com/>
RULE { ?x :ancestor ?y } WHERE { ?x :parent ?y }
RULE { ?x :ancestor ?z } WHERE { ?x :parent ?y . ?y :ancestor ?z }"""
inferred = shacl_rs.infer_rules(data_turtle, rules)

rule_set = shacl_rs.RuleSet(rules)      # parse once
inferred = rule_set.infer(data_turtle)
```

Build and test from the repository root with `scripts/test-python.sh`.
