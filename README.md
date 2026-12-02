# shacl-rs

A SHACL 1.2 validation engine in Rust, usable as a Rust library, a
command-line tool, a WebAssembly package for JavaScript, and a Python package.

It validates RDF 1.2 data graphs against SHACL shapes graphs and produces a
validation report. The engine has no global state and does no I/O.

## Status

SHACL 1.2 is still a set of W3C Working Drafts, so this tracks a moving target.

| Part of SHACL 1.2 | State |
| --- | --- |
| Core | Implemented. Passes all 174 Core tests of the W3C test suite. |
| SHACL-SPARQL | Not implemented yet |
| Node expressions (beyond constants) | Not implemented yet |
| Inference rules, UI ordering | Not implemented yet |

Shapes that use a part that is not implemented are reported as a failure
("unsupported feature"); they are never silently skipped.
[CONFORMANCE.md](CONFORMANCE.md) has the pass counts per folder of the suite
and the suite commit they were measured against.
[ROADMAP.md](ROADMAP.md) describes what comes next and how to pick the work up.

## Command line

```sh
cargo install --path crates/shacl-rs-cli

shacl-rs validate --data examples/people.ttl
shacl-rs validate --data data.ttl --shapes shapes.ttl
shacl-rs validate --data data.ttl --shapes shapes.ttl --format turtle   # or json
shacl-rs validate --data data.ttl --shapes shapes.ttl --allow-severity warning info
```

Input is Turtle 1.2 (`.ttl`) or N-Triples 1.2 (`.nt`). Without `--shapes`, the
data file is used as the shapes graph too. `--allow-severity` lists severities
that are still reported but do not make the data non-conforming.

Exit status: `0` the data conforms, `1` it does not, `2` validation could not
be carried out (unreadable input, an ill-formed shape, an unsupported feature).

## Rust

```rust
use shacl_rs::{Options, Shapes, io, validate};

let shapes = Shapes::compile(&io::parse_turtle(shapes_text, None)?);
let data = io::parse_turtle(data_text, None)?;

let report = validate(&data, &shapes, &Options::default())?;
println!("conforms: {}", report.conforms);
for result in &report.results {
    println!("{} {}", result.focus_node, result.messages[0].value());
}
println!("{}", report.to_turtle()); // or report.to_json()
```

`Shapes::compile` does the work once; the result can validate any number of
data graphs and can be shared between threads. `validate` returns `Err` for a
SHACL *failure*: there is then no report, and the data is neither conforming
nor non-conforming.

## JavaScript (WebAssembly)

```sh
cd crates/shacl-rs-js
wasm-pack build --target web --out-dir pkg --release        # browsers, bundlers
wasm-pack build --target nodejs --out-dir pkg-node --release
```

```js
import init, { validate, Shapes } from "./pkg/shacl_rs_js.js";
await init();

const report = validate(dataTurtle, shapesTurtle);
report.conforms;                       // boolean
report.results[0].focusNode.value;     // plain objects, see the .d.ts
report.turtle;                         // the report as Turtle

const shapes = new Shapes(shapesTurtle);   // compile once
shapes.validate(dataTurtle, { allowSeverity: ["warning"] });
```

Errors are thrown as `ShaclParseError` (bad input text) or `ShaclFailure`
(validation could not be carried out), each with a `kind`. The module is about
2.1 MB, 0.6 MB gzipped.

## Python

```sh
scripts/test-python.sh          # builds into .venv and runs the tests
```

```python
import shacl_rs

report = shacl_rs.validate(data_turtle, shapes_turtle)
report.conforms
report.results[0]["messages"][0]["value"]
report.to_turtle()

shapes = shacl_rs.Shapes(shapes_turtle)     # compile once
shapes.validate(data_turtle, allow_severity=["warning"])
```

Errors are raised as `shacl_rs.ParseError` (a `ValueError`) or
`shacl_rs.ShaclFailure`. Validation releases the GIL.

Results have the same structure in the JSON report, in JavaScript and in
Python: `focusNode`, `resultPath`, `value`, `severity`,
`sourceConstraintComponent`, `sourceShape`, `messages`, `generatedMessage` and
`details`.

## Layout

| Path | Contents |
| --- | --- |
| `crates/shacl-rs` | The engine |
| `crates/shacl-rs-cli` | The `shacl-rs` binary |
| `crates/shacl-rs-js` | WebAssembly/JavaScript bindings (wasm-bindgen) |
| `crates/shacl-rs-py` | Python bindings (pyo3, built with maturin) |
| `crates/shacl-rs-testsuite` | Runner for the W3C test suite |
| `examples/` | Small files to try the validator on |
| `scripts/` | Build-and-test scripts for the two binding packages |
| `vendor/data-shapes` | `w3c/data-shapes` as a git submodule (specifications and tests) |

Inside the engine, a shapes graph is compiled once into an immutable model
(`compile.rs`, `ir.rs`). A validation run (`validate/`) resolves targets,
checks conditions, computes value nodes and calls one validator per constraint
component. Reports are plain data first (`report.rs`); RDF and JSON are
serialisation steps. `rdf.rs` is the only module that names the `oxrdf` crate.

## Development

```sh
git submodule update --init          # fetch the W3C test suite
cargo test --workspace               # unit tests, engine tests, the W3C suite
cargo test -p shacl-rs-testsuite --test w3c -- core/node    # one folder
cargo run -p shacl-rs-testsuite -- --failures               # explain failing tests
cargo run -p shacl-rs-testsuite -- --conformance CONFORMANCE.md --earl earl.ttl
scripts/test-js.sh                   # needs wasm-pack and node
scripts/test-python.sh               # needs python 3.9+ (uses uv if present)
```

The two scripts also run every W3C validate case through the binding and
compare the outcome with the native engine's.

Tests that are expected not to pass are listed with a reason in
`crates/shacl-rs-testsuite/ignored.toml`. A test listed there by name that
starts passing makes `cargo test` fail until its line is removed.

The `oxrdf` family of crates is pinned to exact versions in the root
`Cargo.toml`; its crates are version-locked to each other, so upgrade them
together. `cargo build --workspace` builds the Python binding crate too, which
needs a Python 3 installation to link against.

## Design notes

- **Messages.** A result carries the `sh:message` values its shape declares.
  If there are none, the engine generates one that states the broken rule
  (`Options::default_messages`; `generated_message` marks these).
- **Details.** Results of `sh:node`, `sh:and`, `sh:or`, `sh:someValue`,
  `sh:memberShape` and `sh:reifierShape` carry the nested results that explain
  them as `sh:detail`, up to `Options::detail_depth` levels (8 by default, 0 to
  turn off).
- **Recursive shapes.** SHACL leaves validation with recursive shapes
  undefined. Here, when a conformance check comes back to a (shape, node) pair
  that is already being checked, it is assumed to conform if the cycle only
  goes through `sh:node`, `sh:property`, `sh:and`, `sh:or` and the like. If the
  cycle goes through negation, counting (`sh:not`, `sh:xone`, qualified maximum
  counts), a condition or `sh:targetWhere`, validation fails instead of
  guessing.
- **Nesting depth.** Shapes may nest 256 levels deep by default
  (`Options::max_depth`); beyond that, validation fails rather than exhausting
  the stack.
- **Ill-formed shapes.** A shape that breaks a syntax rule is a failure when it
  is used, and is listed by `Shapes::diagnostics` either way.
- **Regular expressions.** `sh:pattern` uses the `regex` crate, which is not
  identical to XPath regular expressions: back-references and character-class
  subtraction are not available.
- **Order.** Results are sorted (focus node, path, component, value, shape), so
  the same input gives the same report. Blank-node labels of parsed files are
  random per parse, so they differ between runs.

## Licence

MIT OR Apache-2.0.
