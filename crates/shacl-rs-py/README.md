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

Build and test from the repository root with `scripts/test-python.sh`.
