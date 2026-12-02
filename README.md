# shacl-rs

A SHACL 1.2 engine in Rust, usable as a Rust library, a command-line tool, a
WebAssembly package for JavaScript, and a Python package.

It validates RDF 1.2 data graphs against SHACL shapes graphs and produces a
validation report, and it executes inference rules and returns the triples
they infer: the rules of a shapes graph, or rules written in the text
language SPARQL-RL. The engine has no global state and does no I/O.

## Status

SHACL 1.2 is still a set of W3C Working Drafts, so this tracks a moving target.

| Part of SHACL 1.2 | State |
| --- | --- |
| Core | Implemented. Passes all 174 Core tests of the W3C test suite. |
| SHACL-SPARQL | Implemented: `sh:sparql` constraints, SPARQL-based constraint components, the node expressions `sh:select` and `sh:sparqlExpr`, and SPARQL functions declared in the shapes graph. Passes all 99 SPARQL tests of the suite. |
| Node expressions | Implemented: the function library (`shnex:` and `sparql:`), custom functions, `sh:expression` and `sh:nodeByExpression`. Passes all 284 node expression tests of the suite, 6 of them with a caveat about the way decimals are written (see [Node expressions](#node-expressions)). The optional "Dynamic SHACL" dialect is not implemented yet; it is the last item on the roadmap. |
| Inference rules | Implemented: triple rules, SPARQL rules, SPARQL rule templates, conditions, layers, order, run-once rules, expected predicates, temporary triples, rule sets, and the rules entailment regimes for validation. Passes all 48 inference rule tests of the suite. See [Inference rules](#inference-rules). |
| UI | Only the orderings that have tests: presentation order, role precedence and table columns. Passes the 4 ordering tests of the suite, which are still proposed. See [UI ordering](#ui-ordering). |
| SPARQL-RL | Implemented: the rules language SPARQL 1.2 RL, `RULE { } WHERE { }`, with negation, assignment, grouping and aggregation, data blocks and matching of the base graph. Passes all 367 tests of its suite. `IMPORTS` is not resolved. See [SPARQL-RL](#sparql-rl). |

That is all 609 tests of the suite's main manifest, and all 367 SPARQL-RL
tests, which have a manifest of their own. What is not implemented: custom
targets (`sh:target`), the optional "Dynamic SHACL" dialect, and entailment
regimes other than the rules of the shapes graph.

Shapes that use a part that is not implemented are reported as a failure
("unsupported feature"); they are never silently skipped.
[CONFORMANCE.md](CONFORMANCE.md) has the pass counts per folder of the suite
and the suite commit they were measured against.
[ROADMAP.md](ROADMAP.md) describes what comes next and how to pick the work up.

## Command line

```sh
cargo install --path crates/shacl-rs-cli

shacl-rs validate --data examples/people.ttl
shacl-rs validate --data examples/orders.ttl          # SHACL-SPARQL
shacl-rs validate --data examples/library.ttl         # node expressions
shacl-rs validate --data data.ttl --shapes shapes.ttl
shacl-rs validate --data data.ttl --shapes shapes.ttl --format turtle   # or json
shacl-rs validate --data data.ttl --shapes shapes.ttl --allow-severity warning info

shacl-rs infer --data examples/family.ttl             # inference rules
shacl-rs infer --data data.ttl --shapes rules.ttl --format ntriples
shacl-rs infer --data data.ttl --shapes rules.ttl --rule-set http://example.com/MyRules
shacl-rs infer --data data.ttl --shapes rules.ttl --with-data > entailed.ttl

shacl-rs infer --data examples/exposure.ttl --rules examples/exposure.srl   # SPARQL-RL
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

A node expression of the shapes graph can also be evaluated on its own:

```rust
use shacl_rs::evaluate;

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
use shacl_rs::infer;

let inferred = infer(&data, &shapes, &Options::default(), &[])?;   // all rules
let inferred = infer(&data, &shapes, &Options::default(), &[rule_set_iri])?;
println!("{}", io::to_turtle(&inferred, &[("ex", "http://example.com/")]));
```

A SPARQL-RL rule set is parsed once and evaluated on any number of graphs:

```rust
use shacl_rs::srl::{self, RuleSet};

let rules = RuleSet::parse(rules_text, None)?;   // the second argument is a base IRI
let inferred = srl::infer(&data, &rules, &Options::default())?;
println!("{}", io::to_turtle(&inferred, &[]));
```

`RuleSet::parse` returns an `srl::Error` that says whether the text has a
syntax error (with line and column), a rule is not well-formed, or the rules
cannot be stratified.

The orderings of SHACL UI are functions of the shapes graph in the module
`shacl_rs::ui`: `presentation_order`, `role_precedence` and `table_columns`.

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
import shacl_rs

report = shacl_rs.validate(data_turtle, shapes_turtle)
report.conforms
report.results[0]["messages"][0]["value"]
report.to_turtle()

shapes = shacl_rs.Shapes(shapes_turtle)     # compile once
shapes.validate(data_turtle, allow_severity=["warning"])

inferred = shacl_rs.infer(data_turtle, shapes_turtle)   # or shapes.infer(data_turtle)
inferred["triples"][0]["subject"]["value"]
inferred["turtle"]

shacl_rs.infer_rules(data_turtle, rules_text)   # SPARQL-RL; the same kind of result
rules = shacl_rs.RuleSet(rules_text)            # parse once
rules.infer(data_turtle)
```

Errors are raised as `shacl_rs.ParseError` (a `ValueError`) or
`shacl_rs.ShaclFailure`. Validation and inference release the GIL.

Results have the same structure in the JSON report, in JavaScript and in
Python: `focusNode`, `resultPath`, `value`, `severity`,
`sourceConstraintComponent`, `sourceConstraint`, `sourceShape`, `messages`,
`generatedMessage` and `details`. Inferred triples are objects with `subject`,
`predicate` and `object`, which are terms in the same form as `focusNode`.

## Layout

| Path | Contents |
| --- | --- |
| `crates/shacl-rs` | The engine |
| `crates/shacl-rs-cli` | The `shacl-rs` binary |
| `crates/shacl-rs-js` | WebAssembly/JavaScript bindings (wasm-bindgen) |
| `crates/shacl-rs-py` | Python bindings (pyo3, built with maturin) |
| `crates/shacl-rs-testsuite` | Runner for the W3C test suite |
| `examples/` | Small files to try the validator and the rules on |
| `scripts/` | Build-and-test scripts for the two binding packages |
| `vendor/data-shapes` | `w3c/data-shapes` as a git submodule (specifications and tests) |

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
git submodule update --init          # fetch the W3C test suite
cargo test --workspace               # unit tests, engine tests, the W3C suite
cargo test -p shacl-rs-testsuite --test w3c -- core/node    # one folder
cargo test -p shacl-rs-testsuite --test w3c -- sparql-rl/   # the SPARQL-RL tests
cargo run -p shacl-rs-testsuite -- --failures               # explain failing tests
cargo run -p shacl-rs-testsuite -- --conformance CONFORMANCE.md --earl earl.ttl
cargo run -p shacl-rs-testsuite -- --srl-earl sparql-rl-earl.ttl
scripts/test-js.sh                   # needs wasm-pack and node
scripts/test-python.sh               # needs python 3.9+ (uses uv if present)
```

The two scripts also run every W3C validate case through the binding and
compare the outcome with the native engine's. That includes the cases that
execute rules before validating.

Tests that are expected not to pass are listed with a reason in
`crates/shacl-rs-testsuite/ignored.toml`. A test listed there by name that
starts passing makes `cargo test` fail until its line is removed.

The `oxrdf` family of crates is pinned to exact versions in the root
`Cargo.toml`; its crates are version-locked to each other, so upgrade them
together. `cargo build --workspace` builds the Python binding crate too, which
needs a Python 3 installation to link against.

## Inference rules

A shapes graph can hold rules that derive new triples from a data graph.
`infer` executes them and returns the inferred triples: what the rules
produce that the data graph does not have. The data graph is never changed.
`examples/family.ttl` shows a triple rule, a SPARQL rule and a rule template.

- **Rule types.** `sh:TripleRule` (a triple for every combination of the
  nodes that the node expressions at `sh:subject`, `sh:predicate` and
  `sh:object` produce; a missing one stands for the focus node),
  `sh:SPARQLRule` (the triples of the CONSTRUCT query at `sh:construct`), and
  the rule types a shapes graph declares itself as a `sh:SPARQLRuleTemplate`,
  a query with parameters. A rule with several types is executed with the
  first one that works.
- **Focus nodes.** A rule that a shape links to with `sh:rule` is executed for
  each target node of that shape that conforms to the `sh:condition` shapes of
  the rule; a shape that is deactivated contributes no targets. A node that
  several shapes target is processed once. In a query the focus node is
  `$this`. A rule that no shape links to is a global rule and is executed
  once, without a focus node.
- **Execution.** Rules read the data graph together with everything inferred
  so far. They run layer by layer in ascending `sh:layer`. Within a layer, the
  rules with `sh:runOnce true` run once, then the others run again and again,
  in ascending `sh:order`, until an iteration infers nothing new. Rules of the
  same order do not see each other's triples of the current iteration; rules
  of a higher order do. Layers and orders are compared as numbers, so `1` and
  `1.0` are the same.
- **What a query sees.** The default graph is the data graph plus the
  inferred triples. The named graph `<urn:graph:base>` is the data graph as
  it was given. `NOW()` has the same value in every rule of one execution.
  Pre-binding works as in SHACL-SPARQL, for `$this` and for the parameters of
  a template, and the template of the CONSTRUCT query can use a pre-bound
  variable that no pattern binds (`CONSTRUCT { $this a ex:T } WHERE {}`). A
  global rule that is not from a template has nothing pre-bound, so it may
  use `MINUS` and the like.
- **Expected values.** `sh:expectedPredicate ex:p` at a rule asks for the
  values that property shapes derive for `ex:p` with `sh:values` and
  `sh:defaultValue` to be there as triples. They are computed once, before
  the first iteration of the rule's layer, and removed after the layer unless
  a rule inferred them too.
- **Temporary triples.** An inferred triple with an inferred reifier that
  says `sh:tempTriple true` is visible to the rules and dropped at the end,
  together with what its reifiers say.
- **Rule sets.** `infer` takes the IRIs of rule sets (`sh:RuleSet`); the rules
  they list with `sh:hasRule` and those of the rule sets they include with
  `sh:includesRuleSet` are executed. Without one, all rules of the shapes
  graph are.
- **Validation.** `sh:entailment sh:RulesEntailment` in the shapes graph
  makes `validate` execute all rules first, and validate the data graph
  together with what they infer. With rule sets as the values of
  `sh:entailment`, only their rules are executed. Any other value of
  `sh:entailment` is an unsupported feature. Without `sh:entailment`,
  validation does not look at rules.
- **Failures.** A rule without a type the engine knows, a rule or rule set
  with a `sh:ruleProcessor`, and a rule of a template without a value for a
  mandatory parameter end the execution with a failure of kind `rule`. A rule
  that breaks a syntax rule, such as a query that does not parse, is an
  ill-formed shapes graph. A failure of a node expression or query of a rule
  fails the execution too. Deactivated rules are not looked at.
- **Limits.** Rules that create a blank node each time they run never stop
  inferring. The execution fails when a layer is still inferring after
  `Options::max_rule_iterations` iterations (1000 by default), or when more
  than `Options::max_inferred_triples` triples have been inferred (one
  million by default). `sh:runOnce true` is the way to write such rules.
- **Speed.** Every iteration executes every rule of the layer on the whole
  graph; there is no incremental evaluation. On a laptop, the six RDFS rules
  of the W3C suite infer 345,000 triples from 90,000 in about four seconds.
- **Not implemented.** Recording which rule produced a triple
  (`sh:sourceRule`, optional) and rule processors. Rules written in
  SPARQL-RL are not part of a shapes graph; see [SPARQL-RL](#sparql-rl).
- **Without SPARQL.** A build without the `sparql` feature executes triple
  rules, and reports SPARQL rules and rule templates as unsupported.

## SPARQL-RL

SPARQL 1.2 RL is a text language for rules, a W3C draft of the same working
group as SHACL 1.2. A rule set is a document of its own, not part of a shapes
graph. `examples/exposure.srl` shows the constructs below on the data in
`examples/exposure.ttl`.

```
PREFIX : <http://example.com/>

RULE { ?x :exposedTo ?v } WHERE { ?x :hasVulnerability ?v }
RULE { ?x :exposedTo ?v } WHERE { ?x :dependsOn ?y . ?y :exposedTo ?v }
RULE { ?x :status :safeToDeploy }
WHERE { ?x a :Component . NOT { ?x :exposedTo ?v } }
```

- **Rules.** The head is a template of triples, the body a sequence of
  elements that are evaluated in the order they are written: triple
  patterns, `FILTER`, `NOT { }` (no match for a pattern), `SET(?v := ...)`
  (a new variable), and `GROUP BY ?k { } [ ?n := COUNT(*) ]` (grouping with
  `COUNT`, `MIN`, `MAX` and `SUM`). Expressions are those of SPARQL, without
  `BOUND`, `COALESCE`, `RAND` and the hash functions. Paths are sequences
  and inverses only (`:p/^:q`); recursion does what `*` and `+` do in SPARQL.
- **Triples.** Everything Turtle 1.2 and SPARQL 1.2 can write: collections,
  blank node property lists, triple terms, reified triples and annotations,
  in data blocks, heads and bodies. A blank node in a body is a variable, and
  a blank node in a head is a new node for every solution.
- **Data blocks.** The triples of `DATA { }` are part of what is inferred and
  are there for the rules to match.
- **The base graph.** `NOT GROUND { }` matches a pattern against the data
  graph as it was given, without the data blocks and without what has been
  inferred, and `WHERE GROUND { }` does so for a whole body. That is how a
  rule fills in a default without reacting to its own output.
- **What a rule set has to satisfy.** Every rule has to be well-formed: a
  variable has a value before an expression or the head uses it, and a
  variable is not set twice, including across `NOT` and `GROUP`. And the
  rules have to have a stratification: a rule must not depend on itself
  through a `NOT`, a `GROUP`, or a rule that runs once. `RuleSet::parse`
  checks both and says which one failed.
- **Evaluation.** The rules are evaluated layer by layer of a
  stratification, so that a rule with `NOT` or `GROUP` only runs when the
  rules it depends on are complete. In a layer, the rules that run once come
  first: those with `SET` or `GROUP`, a blank node in the head, or a variable
  inside a triple term of the head. The other rules then run until they
  infer nothing new; a rule is run again only when a rule it depends on has
  inferred something.
- **The result** is the inference graph: the triples of the data blocks and
  those the rules produce, without the triples that are in the data graph.
  A triple that is not an RDF triple is left out: the syntax allows a
  literal as a subject, and a variable can have any term as its value.
- **`NOW()`** has the same value in every rule of one evaluation. `BNODE()`,
  `UUID()` and `STRUUID()` give a new value for every call.
- **Functions called by an IRI** are the casts to XSD datatypes, such as
  `xsd:integer(?x)`. Any other is an unsupported feature, reported when the
  rule set is evaluated.
- **`IMPORTS`** is parsed, but a rule set that has it is an unsupported
  feature: the engine does no I/O and so does not fetch rule sets. The
  specification leaves support for it optional and asks for an error.
- **Limits.** `Options::max_inferred_triples` (one million by default) ends
  the evaluation with a failure. `Options::max_rule_iterations` does not
  apply: only the rules that run once can create new terms, so the others
  come to an end by themselves.
- **Speed.** Evaluation is naive: a rule that is run again is run on the
  whole graph. On a laptop, the closure of a chain of 300 steps (45,000
  triples) takes about six seconds, which is the unfavourable case; four
  RDFS-style rules that infer 230,000 triples from 40,000 take about two.
- **Without SPARQL.** Rule bodies are evaluated on the SPARQL engine. A build
  without the `sparql` feature still parses and checks rule sets and infers
  their data blocks, and reports the evaluation of a rule as unsupported.

## UI ordering

SHACL 1.2 UI describes how shapes drive forms and views. Of that, the engine
has the three orderings that the W3C suite tests, as functions of the shapes
graph in `shacl_rs::ui`:

- `presentation_order(shapes, node_shape)`: the property shapes and property
  groups of a node shape in the order they are presented. A property shape
  with `sh:group` is a member of that group, a group with `shui:parentGroup`
  is nested in that group, and each sequence is in ascending `sh:order`.
  Members without `sh:order` take `shui:defaultOrder` of the global
  configuration if there is one, and come last otherwise.
- `role_precedence(shapes, node_shape, role)`: the property shapes that have a
  property role, those with a qualified annotation first, by the `sh:order`
  of the annotation.
- `table_columns(shapes, property_shape)`: the columns of a
  `shui:ValueTableViewer`, from the node shape at `sh:node`.

Ties are broken by the identifier of the member, not by its label as the
specification suggests, and `shui:hidden` is not applied: it depends on the
node being shown. Nothing else of SHACL UI is implemented; rendering is not
what this engine is for.

## Node expressions

A node expression computes a list of nodes while a shape is being used. It
can be the value of `sh:targetNode`, `sh:values`, `sh:defaultValue` and
`sh:deactivated`, and it is what the constraints `sh:expression` and
`sh:nodeByExpression` are made of. `examples/library.ttl` shows each of them.

- **Functions.** Everything in SHACL 1.2 Node Expressions: constants, lists,
  `shnex:var`, `shnex:pathValues`, `shnex:exists`, `shnex:if`,
  `shnex:distinct`, `shnex:intersection`, `shnex:concat`, `shnex:remove`,
  `shnex:filterShape`, `shnex:limit`, `shnex:offset`, `shnex:orderBy`,
  `shnex:flatMap`, `shnex:findFirst`, `shnex:matchAll`, `shnex:count`,
  `shnex:min`, `shnex:max`, `shnex:sum`, `shnex:instancesOf`,
  `shnex:nodesMatching`, `shnex:conformsToShape`, the 77 `sparql:` functions,
  and `sh:select` and `sh:sparqlExpr` from SHACL-SPARQL.
- **Custom functions.** A shapes graph can declare list parameter functions
  and named parameter functions with `sh:bodyExpression`; their bodies read
  the arguments with `shnex:arg`. A list parameter function is also available
  to the queries of the shapes graph as a SPARQL function with the same IRI.
- **Derived values.** `shnex:pathValues ex:p` returns the values in the data
  graph plus what property shapes with `sh:path ex:p` derive with `sh:values`
  (or, if there is still no value, `sh:defaultValue`). A property shape counts
  for a node if the node is a target of the shape, or of a node shape that
  has it as `sh:property`.
- **Order.** Where the specification leaves the order of output nodes to the
  implementation (`shnex:pathValues`, `shnex:instancesOf`,
  `shnex:nodesMatching`), they come out sorted, so `shnex:limit` and
  `shnex:findFirst` give the same answer on every run. `shnex:intersection`
  keeps the order of its first member.
- **Failures.** An expression that fails makes validation fail. A blank node
  that is not a well-formed expression makes the shape that uses it
  ill-formed. Functions that call themselves end in a failure when
  `Options::max_depth` is reached.
- **Results.** A result of `sh:expression` has the expression as
  `sh:sourceConstraint`. If that is a blank node, the report graph also holds
  the triples that describe it. A result of `sh:nodeByExpression` has the
  shape that was not conformed to as `sh:sourceConstraint`, and explains
  itself with `sh:detail`.
- **Decimals.** Numbers come out as the SPARQL engine writes them: the
  `xsd:decimal` four is `4`, where the W3C suite expects `4.0` in six tests
  (`ceil`, `floor`, `round`, `divide`, `seconds`, and one `sum`). The test
  runner accepts two `xsd:decimal` literals with the same value as the same
  node, and `CONFORMANCE.md` lists the tests that pass only for that reason.
- **Not implemented.** "Dynamic SHACL", the optional dialect in which the
  parameters of the Core constraint components can be expressions.
- **Without SPARQL.** The `sparql:` functions, `shnex:min`, `shnex:max`,
  `shnex:sum` and `shnex:orderBy` are defined by SPARQL and are reported as
  unsupported in a build without the `sparql` feature. The rest works.

## SHACL-SPARQL

Queries run on the [Oxigraph](https://github.com/oxigraph/oxigraph) SPARQL
crates, over the data graph as the default graph. `examples/orders.ttl` shows
a constraint and a constraint component.

- **Pre-binding.** `$this`, `$value` (in ASK validators) and component
  parameters are pre-bound as the specification defines it, by *values
  insertion*: every basic graph pattern, path pattern and `GRAPH ?var` of the
  query is joined with a one-row table of the pre-bound variables. So a
  pre-bound variable is visible inside `OPTIONAL`, `EXISTS`, `UNION` branches
  and sub-selects, including before their `LIMIT` and `GROUP BY`.
- **Blank nodes and triple terms** can be focus nodes and are pre-bound as the
  very nodes of the data graph.
- **Results.** The focus node is always the node being validated. `sh:value`
  is `?value`, or the focus node in a node shape; `sh:resultPath` is `?path`
  if it is an IRI, otherwise the shape's path; the message is `?message`, or
  the messages declared for the constraint with `{?var}` and `{$var}` filled
  in. Results of `sh:sparql` carry `sh:sourceConstraint`. A solution with
  `?failure` bound to true is a failure.
- **Refused queries.** A query with `MINUS`, with `VALUES` or `AS` on a
  pre-bound variable, with `SERVICE`, or with `$PATH` anywhere but in
  predicate position makes its shape ill-formed, as does a query that does not
  parse. `FROM`, and calls to functions that are neither built in, nor XSD
  casts, nor declared in the shapes graph, are reported as unsupported.
- **Functions.** A list parameter function that the shapes graph declares
  with `sh:bodyExpression` can be called in a query by its IRI. An argument
  that is an error or a blank node makes the call an error, except that an
  argument in error for a parameter with `sh:optional true` is passed on as
  "no value". A body that does not produce exactly one node is an error.
- **Node expressions.** In `sh:select` and `sh:sparqlExpr`, the variables of
  the scope are pre-bound as well: `$value` in an expression constraint, and
  `$arg0`, `$arg1`, … in the body of a list parameter function.
- **Zero-length paths.** `<a> ex:p* ?x` has the solution `?x = <a>` even if
  `<a>` does not occur in the data, as SPARQL defines it. The SPARQL engine
  only matches such a path at nodes of the graph, so the engine adds the
  missing solution where an end of the path is a constant or a pre-bound
  variable. `?p rdfs:subPropertyOf* rdfs:label` relies on it.
- **Not implemented.** Result annotations (`sh:resultAnnotation`, optional in
  the specification).
- **Without SPARQL.** The engine crate has a cargo feature `sparql`, on by
  default. Built with `default-features = false` it has no SPARQL
  dependencies, and reports shapes that need SPARQL as unsupported.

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
- **Entailment.** A shapes graph with `sh:entailment` gets what it asks for
  or a failure: the rules of the shapes graph are executed (see
  [Inference rules](#inference-rules)), any other regime is unsupported.
- **Nesting depth.** Shapes and node expressions may nest 256 levels deep by
  default (`Options::max_depth`); beyond that, validation fails rather than
  exhausting the stack. Functions of the shapes graph may call each other
  through SPARQL queries 8 levels deep.
- **Ill-formed shapes.** A shape that breaks a syntax rule is a failure when it
  is used, and is listed by `Shapes::diagnostics` either way.
- **Regular expressions.** `sh:pattern` uses the `regex` crate, which is not
  identical to XPath regular expressions: back-references and character-class
  subtraction are not available.
- **Order.** Results are sorted (focus node, path, component, value, shape,
  SPARQL constraint), so the same input gives the same report. Blank-node
  labels of parsed files are random per parse, so they differ between runs.

## Licence

MIT OR Apache-2.0.
