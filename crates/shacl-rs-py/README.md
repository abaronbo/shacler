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

Build and test from the repository root with `scripts/test-python.sh`.
