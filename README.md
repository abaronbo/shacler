# shacl-rs

A SHACL 1.2 validation engine in Rust.

It validates RDF 1.2 data graphs against SHACL shapes graphs and produces a
validation report, as a library and as a command-line tool. The engine has no
global state and does no I/O, so it also compiles to WebAssembly.

## Status

SHACL 1.2 is still a set of W3C Working Drafts, so this tracks a moving target.

| Part of SHACL 1.2 | State |
|---|---|
| Core | Implemented. Passes all 174 Core tests of the W3C test suite. |
| SHACL-SPARQL | Not implemented yet |
| Node expressions (beyond constants) | Not implemented yet |
| Inference rules, UI ordering | Not implemented yet |

Shapes that use a part that is not implemented are reported as a failure
("unsupported feature"); they are never silently skipped.
[CONFORMANCE.md](CONFORMANCE.md) has the pass counts per folder of the suite
and the suite commit they were measured against.

## Command line

```sh
cargo install --path crates/shacl-rs-cli

shacl-rs validate --data data.ttl --shapes shapes.ttl
shacl-rs validate --data data.ttl --shapes shapes.ttl --format turtle
shacl-rs validate --data data.ttl --shapes shapes.ttl --allow-severity warning info
```

Input is Turtle 1.2 (`.ttl`) or N-Triples 1.2 (`.nt`). Without `--shapes`, the
data file is used as the shapes graph too. `--allow-severity` lists severities
that are still reported but do not make the data non-conforming.

Exit status: `0` the data conforms, `1` it does not, `2` validation could not
be carried out (unreadable input, an ill-formed shape, an unsupported feature).

## Library

```rust
use shacl_rs::{Options, Shapes, io, validate};

let shapes = Shapes::compile(&io::parse_turtle(shapes_text, None)?);
let data = io::parse_turtle(data_text, None)?;

let report = validate(&data, &shapes, &Options::default())?;
println!("conforms: {}", report.conforms);
for result in &report.results {
    println!("{} {}", result.focus_node, result.source_constraint_component);
}
println!("{}", report.to_turtle());
```

`Shapes::compile` does the work once; the result can validate any number of
data graphs and can be shared between threads. `validate` returns `Err` for a
SHACL *failure*: there is then no report, and the data is neither conforming
nor non-conforming.

## Layout

| Path | Contents |
|---|---|
| `crates/shacl-rs` | The engine |
| `crates/shacl-rs-cli` | The `shacl-rs` binary |
| `crates/shacl-rs-testsuite` | Runner for the W3C test suite |
| `vendor/data-shapes` | `w3c/data-shapes` as a git submodule (specifications and tests) |

Inside the engine, a shapes graph is compiled once into an immutable model
(`compile.rs`, `ir.rs`). A validation run (`validate/`) resolves targets,
checks conditions, computes value nodes and calls one validator per constraint
component. Reports are plain data first (`report.rs`); RDF is a serialisation
step. `rdf.rs` is the only module that names the `oxrdf` crate.

## Development

```sh
git submodule update --init          # fetch the W3C test suite
cargo test --workspace               # unit tests, engine tests, the W3C suite
cargo test -p shacl-rs-testsuite --test w3c -- core/node    # one folder
cargo run -p shacl-rs-testsuite -- --failures               # explain failing tests
cargo run -p shacl-rs-testsuite -- --conformance CONFORMANCE.md --earl earl.ttl
cargo build -p shacl-rs --target wasm32-unknown-unknown     # WebAssembly check
```

Tests that are expected not to pass are listed with a reason in
`crates/shacl-rs-testsuite/ignored.toml`. A test listed there by name that
starts passing makes `cargo test` fail until its line is removed.

The `oxrdf` family of crates is pinned to exact versions in the root
`Cargo.toml`; its crates are version-locked to each other, so upgrade them
together.

## Design notes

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

## Licence

MIT OR Apache-2.0.
