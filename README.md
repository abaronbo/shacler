# shacler

A SHACL 1.2 engine in Rust, usable as a Rust library, a command-line tool, a
WebAssembly package for JavaScript, and a Python package. RDF parsing and
SPARQL come from the [Oxigraph](https://github.com/oxigraph/oxigraph) crates.

It covers these parts of SHACL 1.2 and passes all of their tests in the W3C
test suite:

| Part | Tests passed |
| --- | ---: |
| Core | 173 / 173 |
| SHACL-SPARQL | 100 / 100 |
| Node expressions | 284 / 284 |
| Inference rules | 48 / 48 |
| UI ordering | 4 / 4 |
| SPARQL-RL | 367 / 367 |

Not implemented: custom targets (`sh:target`), the optional "Dynamic SHACL"
dialect, and entailment regimes other than the rules of the shapes graph.
Shapes that use them fail as "unsupported feature".

## Command line

```sh
cargo install --path crates/shacler-cli

shacler validate --data examples/people.ttl
shacler validate --data examples/orders.ttl          # SHACL-SPARQL
shacler validate --data examples/library.ttl         # node expressions
shacler validate --data data.ttl --shapes shapes.ttl
shacler validate --data data.ttl --shapes shapes.ttl --format turtle   # or json
shacler validate --data data.ttl --shapes shapes.ttl --allow-severity warning info

shacler infer --data examples/family.ttl             # inference rules
shacler infer --data data.ttl --shapes rules.ttl --format ntriples
shacler infer --data data.ttl --shapes rules.ttl --rule-set http://example.com/MyRules
shacler infer --data data.ttl --shapes rules.ttl --with-data > entailed.ttl

shacler infer --data examples/exposure.ttl --rules examples/exposure.srl   # SPARQL-RL
```

Input is Turtle 1.2 (`.ttl`) or N-Triples 1.2 (`.nt`). Without `--shapes`, the
data file is used as the shapes graph too. `--allow-severity` lists severities
that are still reported but do not make the data non-conforming.

`infer` prints the triples that the rules of the shapes graph infer, as Turtle
or N-Triples; with `--with-data`, the data graph is printed with them.
`--rule-set` can be repeated. `validate` executes rules as well if the shapes
graph asks for it with `sh:entailment`, as `examples/family.ttl` does.

With `--rules`, `infer` evaluates a SPARQL-RL rule set instead of the rules of
a shapes graph. `--shapes` and `--rule-set` do not go with it. The Turtle it
prints uses the prefixes that the rule set declares.

Exit status of `validate`: `0` the data conforms, `1` it does not, `2`
validation could not be carried out (unreadable input, an ill-formed shape, an
unsupported feature). Exit status of `infer`: `0` the rules were executed,
`2` they could not be.

## Rust

```rust
use shacler::{Options, Shapes, io, validate};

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

A node expression of the shapes graph can also be evaluated on its own:

```rust
use shacler::evaluate;

// `node` is the expression's node in the shapes graph, for example the blank
// node of `[ shnex:count [ shnex:pathValues ex:employee ] ]`.
let expression = shapes.expression(&node)?;
let nodes = evaluate(&data, &expression, &Options::default(), Some(&focus_node), &[])?;
```

The last argument gives the variables that `shnex:var` reads, as (name, node)
pairs. The JavaScript and Python packages do not have this entry point yet.

Inference rules are executed with `infer`, which returns the inferred triples
as a graph:

```rust
use shacler::infer;

let inferred = infer(&data, &shapes, &Options::default(), &[])?;   // all rules
let inferred = infer(&data, &shapes, &Options::default(), &[rule_set_iri])?;
println!("{}", io::to_turtle(&inferred, &[("ex", "http://example.com/")]));
```

A SPARQL-RL rule set is parsed once and evaluated on any number of graphs:

```rust
use shacler::srl::{self, RuleSet};

let rules = RuleSet::parse(rules_text, None)?;   // the second argument is a base IRI
let inferred = srl::infer(&data, &rules, &Options::default())?;
println!("{}", io::to_turtle(&inferred, &[]));
```

`RuleSet::parse` returns an `srl::Error` that says whether the text has a
syntax error (with line and column), a rule is not well-formed, or the rules
cannot be stratified.

The orderings of SHACL UI are functions of the shapes graph in the module
`shacler::ui`: `presentation_order`, `role_precedence` and `table_columns`.

## JavaScript (WebAssembly)

```sh
cd crates/shacler-js
wasm-pack build --target web --out-dir pkg --release        # browsers, bundlers
wasm-pack build --target nodejs --out-dir pkg-node --release
```

```js
import init, { validate, Shapes } from "./pkg/shacler_js.js";
await init();

const report = validate(dataTurtle, shapesTurtle);
report.conforms;                       // boolean
report.results[0].focusNode.value;     // plain objects, see the .d.ts
report.turtle;                         // the report as Turtle

const shapes = new Shapes(shapesTurtle);   // compile once
shapes.validate(dataTurtle, { allowSeverity: ["warning"] });

const inferred = infer(dataTurtle, shapesTurtle);   // or shapes.infer(dataTurtle)
inferred.triples[0].subject.value;     // { subject, predicate, object } terms
inferred.turtle;                       // the inferred triples as Turtle

inferRules(dataTurtle, rulesText);     // SPARQL-RL; the same kind of result
const rules = new RuleSet(rulesText);  // parse once
rules.infer(dataTurtle);
```

Errors are thrown as `ShaclParseError` (bad input text) or `ShaclFailure`
(validation or the rules could not be carried out), each with a `kind`. The
module is about 5.2 MB, 1.3 MB gzipped; a little over half of that is the
SPARQL engine.

## Python

```sh
scripts/test-python.sh          # builds into .venv and runs the tests
```

```python
import shacler

report = shacler.validate(data_turtle, shapes_turtle)
report.conforms
report.results[0]["messages"][0]["value"]
report.to_turtle()

shapes = shacler.Shapes(shapes_turtle)     # compile once
shapes.validate(data_turtle, allow_severity=["warning"])

inferred = shacler.infer(data_turtle, shapes_turtle)   # or shapes.infer(data_turtle)
inferred["triples"][0]["subject"]["value"]
inferred["turtle"]

shacler.infer_rules(data_turtle, rules_text)   # SPARQL-RL; the same kind of result
rules = shacler.RuleSet(rules_text)            # parse once
rules.infer(data_turtle)
```

Errors are raised as `shacler.ParseError` (a `ValueError`) or
`shacler.ShaclFailure`. Validation and inference release the GIL.

Results have the same structure in the JSON report, in JavaScript and in
Python: `focusNode`, `resultPath`, `value`, `severity`,
`sourceConstraintComponent`, `sourceConstraint`, `sourceShape`, `messages`,
`generatedMessage` and `details`. Inferred triples are objects with `subject`,
`predicate` and `object`, which are terms in the same form as `focusNode`.

## Layout

| Path | Contents |
| --- | --- |
| `crates/shacler` | The engine |
| `crates/shacler-cli` | The `shacler` binary |
| `crates/shacler-js` | WebAssembly/JavaScript bindings (wasm-bindgen) |
| `crates/shacler-py` | Python bindings (pyo3, built with maturin) |
| `crates/shacler-testsuite` | Runner for the W3C test suite |
| `examples/` | Small files to try the validator and the rules on |
| `scripts/` | Build-and-test scripts for the two binding packages |

Inside the engine, a shapes graph is compiled once into an immutable model
(`compile.rs`, `ir.rs`). A validation run (`validate/`) resolves targets,
checks conditions, computes value nodes and calls one validator per constraint
component. Reports are plain data first (`report.rs`); RDF and JSON are
serialisation steps. `rdf.rs` is the only module that names the `oxrdf` crate,
and `sparql.rs` (with the dataset adapter in `rdf.rs`) the only one that names
the SPARQL crates `spargebra` and `spareval`. Node expressions are compiled in
`compile/expr.rs` and evaluated in `validate/expr.rs`; rules are compiled in
`compile/rules.rs` and executed in `validate/rules.rs`, which runs them over a
copy of the data graph that grows with what is inferred. `ui.rs` holds the
orderings of SHACL UI. `srl/` is SPARQL-RL: a lexer and a parser of its own,
the checks on rule sets, and the evaluation, which hands each rule body to
the SPARQL engine as query algebra.

## Development

```sh
git clone --depth 1 -b gh-pages https://github.com/w3c/data-shapes vendor/data-shapes   # the W3C test suite
cargo test --workspace               # unit tests, engine tests, the W3C suite
cargo test -p shacler-testsuite --test w3c -- core/node    # one folder
cargo test -p shacler-testsuite --test w3c -- sparql-rl/   # the SPARQL-RL tests
cargo run -p shacler-testsuite -- --failures               # explain failing tests
cargo run -p shacler-testsuite -- --earl earl.ttl --srl-earl sparql-rl-earl.ttl   # EARL reports
scripts/test-js.sh                   # needs wasm-pack and node
scripts/test-python.sh               # needs python 3.9+ (uses uv if present)
```
