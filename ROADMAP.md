# Roadmap and handoff

This file is for whoever continues the work, person or agent. It says where
the project stands, what was decided and should not be reopened, how to work in
the repository, and what to build next, in order, with the facts already
gathered for each step.

Last updated 2026-12-02, after M4. Read [README.md](README.md) first for what
the project is and how to run it.

## 1. Where things stand

| Milestone | Scope | State |
| --- | --- | --- |
| M0 | Workspace, RDF 1.2 graph facade, W3C test harness | Done |
| M1–M2 | SHACL 1.2 Core validation, command-line tool | Done: 174 of 174 Core tests |
| M2b | Generated result messages, `sh:detail`, JSON report | Done |
| M3 | WebAssembly/JavaScript and Python packages | Done: both match the native engine on all 287 validate cases |
| M4 | SHACL-SPARQL | Done: all 94 tests of SPARQL validation and the SPARQL node expressions |
| M5 | Node expressions | Not started (the two SPARQL-based expressions exist) |
| M6 | Inference rules, UI ordering | Not started |
| M7 | SPARQL-RL text rules language | Not started, optional |

The W3C suite's main manifest has 609 tests. Their state today
(`CONFORMANCE.md` has the per-folder table):

| Test type | Count | Passing | Needed for the rest |
| --- | ---: | ---: | --- |
| `sht:Validate` requiring Core | 174 | 174 | — |
| `sht:Validate` in `sparql/` | 99 | 94 | M5 for the 5 custom-function tests; see section 4 |
| `sht:Validate` in `node-expr/constraints` | 8 | 0 | M5 |
| `sht:EvalNodeExpr` | 276 | 0 | M5, plus a new test handler |
| `sht:Infer` and `sht:Validate` in `inference-rules/` | 48 | 0 | M6, plus a new test handler |
| `sht:EvalOrder` in `ui/` | 4 | 0 | M6, plus a new test handler |

The git history is local only: there is no remote, and nothing has been pushed
or published.

## 2. Decisions already made

These were settled with the project owner. Build on them; do not reopen them
without asking.

- **Name and place.** `shacl-rs`, in `~/Documents/SmartLab/shacl-rs`.
- **Foundation.** The Oxigraph crates (`oxrdf`, `oxttl`, and for SPARQL
  `spargebra` and `spareval`, which brings `sparopt`), pinned to exact
  versions. Not the `oxigraph` store crate, and not a home-made RDF stack.
- **Targets.** Rust library, CLI, WebAssembly/JS, Python. The engine therefore
  stays free of I/O, clocks, threads and global state.
- **Order of work.** Core first, then bindings, then SPARQL, node expressions,
  rules. Each milestone ends with a measured pass count and a local commit.
- **Licence.** `MIT OR Apache-2.0` in the manifests. There are no LICENSE
  files yet because the copyright holder (the owner personally, or their
  employer) has not been decided. Ask before adding them.
- **No pushing or publishing** without being asked.

## 3. Working in this repository

Commands (Rust was installed with rustup; in a non-login shell run
`source "$HOME/.cargo/env"` first):

```sh
cargo test --workspace                    # everything native, including the W3C suite
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo run -p shacl-rs-testsuite -- --failures          # why each failing test fails
cargo run -p shacl-rs-testsuite -- --conformance CONFORMANCE.md
scripts/test-js.sh                        # WebAssembly package under Node
scripts/test-python.sh                    # Python package in .venv
```

Rules the code follows. Keep them, or change them deliberately and say so.

1. **Only `crates/shacl-rs/src/rdf.rs` names `oxrdf`.** Everything else uses
   the re-exported term types and the `Graph` facade, and passes predicates as
   IRI strings. Oxigraph 0.6 (in development) removes the borrowed `*Ref`
   types; this rule keeps that upgrade inside one file. In the same way, only
   `sparql.rs` names `spargebra` and `spareval`, plus the dataset adapter
   `rdf::query`, which is in `rdf.rs` because it needs the `*Ref` types.
2. **Compile once, validate many times.** `compile.rs` turns a shapes graph
   into the immutable model in `ir.rs`. Adding a constraint component means: a
   `ConstraintKind` variant, a block in `Builder::constraints`, a validator in
   `validate/components.rs`, and a line in `message.rs`. Queries are parsed
   and checked at compile time; only values insertion happens per execution.
3. **Failures are values.** `Result<_, Failure>` everywhere; no panics, no
   `conforms: true` next to a failure. A feature that is not implemented must
   produce `FailureKind::Unsupported`, never be skipped.
4. **No global or thread-local state.** A `Run` owns all per-validation state.
5. **Graph index order is random.** `oxrdf` randomises its index per graph, so
   anything user-visible must be sorted explicitly (results are, in
   `ValidationReport::new`).
6. **Recursive validators stay small.** Functions on the path
   `conforms → validate_shape → execute_shape_based` are kept small on purpose
   so 256 nesting levels fit in a 2 MB debug stack. A test guards this
   (`deep_nesting_fails_instead_of_overflowing_the_stack`).
7. **The test list is a ratchet.** `crates/shacl-rs-testsuite/ignored.toml`
   lists what is expected not to pass, with reasons. When a milestone lands,
   remove its folder line; individual stragglers go back in by exact id with
   the reason.
8. **Bindings stay thin and identical.** Both return the structure of
   `ValidationReport::to_json`. A new option goes into `Options`, then into
   the CLI, `shacl-rs-js` and `shacl-rs-py` (plus the `.pyi` stub and the
   TypeScript block), and into the binding tests. A new result field or
   failure kind needs the same two type declarations updated.
9. **One commit per finished step**, message ending with the co-author line
   used in the existing history. Regenerate `CONFORMANCE.md` in that commit.
10. **The engine builds without SPARQL.** `sparql_off.rs` stands in for
    `sparql.rs` when the cargo feature `sparql` is off, with the same items,
    so no other module needs `cfg`. Run
    `cargo test -p shacl-rs --no-default-features` after touching either.

Where to read the specifications: the submodule has them as HTML, for example
`vendor/data-shapes/shacl12-core/index.html`, `shacl12-sparql/`,
`shacl12-node-expr/`, `shacl12-inference-rules/`, `shacl12-ui/`,
`sparql12-rl/`. They are large; strip the tags and the JSON-LD copies of the
examples before reading. The tests are the tie-breaker when the text is
unclear, and `shacl12-test-suite/tests/*/README.md` documents the newer test
types.

## 4. Done: M4, SHACL-SPARQL

`sh:sparql` constraints, SPARQL-based constraint components (ASK and SELECT
validators) and the node expressions `sh:select` and `sh:sparqlExpr`, usable
at `sh:targetNode`, `sh:values`, `sh:defaultValue` and `sh:deactivated`.

**Tests.** The `sparql/` folder holds 100 tests. The W3C reports page groups
tests by the conformance class each one states with `mf:requires`, not by
folder, so the numbers differ from the folder table in `CONFORMANCE.md`:

| `mf:requires` | Tests | Where | Milestone |
| --- | ---: | --- | --- |
| `sht:SPARQLValidation` | 89 | component 7, node 13, pre-binding 13, property 2, scope-interactions 54 | M4, all pass |
| `sht:SPARQLNodeExpr` | 5 | node 1, property 3, targets 1 | M4, all pass |
| `sht:SPARQLCustomFunctions` | 5 | functions 5 | M5, they build on node expressions |
| `sht:Core` | 1 | scope-interactions 1 | Passes |

The 5 custom-function tests are listed by id in `ignored.toml`; the engine
reports them as unsupported, not as failed.

How it is built, for whoever changes it:

- **Where.** `sparql.rs` (parse, check, rewrite, run), `compile/sparql.rs`
  (prefixes, constraints, components, expressions), `validate/sparql.rs`
  (validators and result mapping), `rdf::query` (dataset adapter).
- **Pre-binding** is values insertion on the `spargebra` algebra, once per
  execution: every BGP, path and `GRAPH ?var`, also inside `EXISTS`, becomes
  `LATERAL(VALUES one-row, pattern)`. The lateral join makes the evaluator
  look the pattern up with the values in place; a plain join would scan the
  pattern first. `PreparedQuery::substitute_variable` is not used at all.
  Measured: about 10 µs per focus node and query on a 250k-triple graph, the
  same order as the equivalent Core shape.
- **Blank nodes** cannot be written in `VALUES`. A pre-bound blank node goes
  into the query as an IRI `urn:x-shacl-rs:bnode:<id>`, and `rdf::query`
  implements `spareval::QueryableDataset` so that this IRI is internalised as
  the blank node. Inside the evaluator it is the blank node, so `isBlank`,
  `sameTerm` and joins behave. Nothing is copied.
- **The focus node of a result is always the node being validated**, not the
  `$this` of the solution: values insertion does not reach a `$this` that is
  only projected, and the tests expect a result anyway
  (`scope-interactions/REVIEW.md`).
- **`spargebra` drops empty groups in joins** (`new_join`), so
  `{ VALUES ?x { 1 } FILTER (...) }` has no BGP left to join the table with.
  That is why the previous point matters. An empty group that is the whole
  pattern, or the inner pattern of a `FILTER`/`BIND`/`OPTIONAL`, is kept.
- **`$PATH`** is replaced at compile time, per constraint, by a path pattern
  built from the shape's `Path` (`Query::with_path`).
- **Failures.** A query that does not parse or breaks a pre-binding rule makes
  the shape ill-formed. `FailureKind::Sparql` is for a query that fails while
  running and for `?failure = true`. Unknown function IRIs and `FROM` are
  `Unsupported`.
- **Feature flags** of the SPARQL crates: `sparql-12`, `sep-0006` (LATERAL,
  required) and `sep-0002` (dates, times and durations in expressions).
- **WebAssembly.** `spareval` reads the clock on every execution, so
  `shacl-rs-js` enables `oxsdatatypes/js` for wasm. The module grew from 2.1
  to 4.7 MB (1.2 MB gzipped).

Left out on purpose:

- Result annotations (`sh:resultAnnotation`): optional in the specification,
  no tests. They would need a field on `ValidationResult` for extra
  property/value pairs.
- `sh:labelTemplate`, and checking parameter values against the constraints
  on their `sh:parameter` declaration (the specification says "MAY").
- `SERVICE`: refused, which the specification allows.

## 5. Then: M5, node expressions

**Goal.** The node expression function library and the two constraint
components that use it. 284 tests: 276 `sht:EvalNodeExpr` (custom 22, shnex
142, shnex-sparql 112) and 8 validation tests for `sh:expression` and
`sh:nodeByExpression`. Also the 5 `sparql/functions` tests.

- **What M4 left in place.** `Expr::Select` and `Run::eval_query` evaluate
  `sh:select` and `sh:sparqlExpr` with `$this` pre-bound. Scope variables
  (`arg0`, named variables) still have to be added: pass them as bindings to
  `Query::select`, and name them in the `prebound` list given to
  `Query::parse`, which is what makes `VALUES`/`AS` on them an error.
- **SPARQL functions declared in the shapes graph** (the 5 `sparql/functions`
  tests, `mf:requires sht:SPARQLCustomFunctions`): a function is an IRI with
  `sh:parameter` declarations and a `sh:bodyExpression`. Register each with
  `QueryEvaluator::with_custom_function` in `Query::run`; the closure must be
  `Send + Sync + 'static`, so it has to own clones of the data `Graph` and the
  `Arc<Compiled>` and start its own `Run`. `check_expression` in `sparql.rs`
  refuses unknown function IRIs today (the `CASTS` list); let declared
  functions through. A function whose body gives no node, or more than one,
  is an error in the SPARQL sense (`singleInstanceOf-001`).

- **Engine.** `ir::Expr` has `Constant` and `Select` today. Add the `shnex:`
  functions (path values, exists, if, distinct, intersection, concat, remove,
  filterShape, limit, offset, orderBy, flatMap, findFirst, matchAll, count,
  min, max, sum, instancesOf, nodesMatching, conformsToShape, …) and evaluate
  them in `Run::eval`, which already takes the focus node. Output is a list
  where order and duplicates matter; evaluation can fail.
- **Blank nodes.** `Builder::expression` treats a blank node with triples of
  its own as a function call (unsupported today, except `sh:select` and
  `sh:sparqlExpr`) and one without as a plain node. Keep that distinction:
  Core test `nodeKind-002` depends on it.
- **`sparql:` wrappers.** These tests require only node-expression support,
  but need the SPARQL function library. `QueryEvaluator::evaluate_expression`
  in `spareval` is public and needs no dataset. Five functions distinguish
  "unbound" from "error" and have to be done by hand: `bound`, `coalesce`,
  `if`, logical and, logical or.
- **Slots already in place.** `sh:targetNode`, `sh:values`, `sh:defaultValue`
  and `sh:deactivated` hold an `Expr`; `sh:deactivated` is evaluated per focus
  node.
- **Harness.** Add a handler for `sht:EvalNodeExpr` in
  `crates/shacl-rs-testsuite/src/lib.rs` (`run_test` dispatches on the test
  type). The action has `sht:nodeExpr`, optional `sht:focusNode`,
  `sht:ignoreOrder` and `sht:scope-XY` variables; the result is an RDF list of
  expected nodes or `sht:Failure`. See `tests/node-expr/README.md`. The engine
  needs a public entry point to evaluate one expression.
- **Optional dialect.** "Dynamic SHACL" lets any parameter be an expression.
  It is optional in the spec; decide with the owner whether to do it.

## 6. Then: M6, inference rules and UI ordering

- **Inference rules** (48 tests: 42 in `inference-rules/`, 6 in
  `inference-rules/rdfs`). `sh:rule` on shapes and global rules,
  `sh:TripleRule`, `sh:SPARQLRule`, conditions, `sh:order`, `sh:layer`,
  `sh:runOnce`, `sh:expectedPredicate`, temporary triples. The engine gets an
  `infer` entry point that returns the inferred triples; the data graph stays
  immutable, so inference works on a copy or an overlay. New harness handler
  for `sht:Infer`: the result is a list of triples written as three-item
  lists, a results-graph URL, or `sht:Failure`. No README defines the
  comparison; treat the list as the set of inferred triples and check against
  the three published implementation reports if in doubt.
- **UI ordering** (4 tests, 2 still proposed): a pure function over the shapes
  graph. See `tests/ui/README.md`. Its specification section on conformance is
  still marked TODO, so this may change.

## 7. Optional: M7, SPARQL-RL

About 370 tests under `tests/sparql-rl/`, with their own root manifest
(`manifest-sparql-rl.ttl`, not included from the main one). It is a
Datalog-style text language (`RULE { } WHERE { }`) with syntax,
well-formedness, stratification and evaluation tests. It needs its own parser.
Only worth doing if full coverage of the reports page matters; ask first.

## 8. Other open items

Not tied to a milestone. Roughly by value.

| Item | Notes |
| --- | --- |
| Use the WebAssembly package in the owner's SHACL playground | `~/shacl-playground` currently runs pySHACL in Pyodide. Build with `wasm-pack build --target web`; the report object is plain data. Ask before changing that project. |
| LICENSE files | Blocked on the copyright holder decision (section 2). `wasm-pack` and `maturin` both warn about their absence. |
| Continuous integration | None yet. Needs: native tests, clippy, fmt, `scripts/test-js.sh`, `scripts/test-python.sh`, with the submodule checked out. |
| Publishing | crates.io name `shacl-rs` was free on 2026-12-01; `shacl` is taken. The npm package is named `shacl-rs-js` by `wasm-pack` (from the crate name) and would need renaming. PyPI name not checked. Wheels are abi3 (CPython 3.9+), built only for this machine so far. |
| Smaller WebAssembly module | `wasm-opt` is switched off in `crates/shacl-rs-js/Cargo.toml` because `wasm-pack` could not download it here. The module is 4.7 MB (1.2 MB gzipped) without it; 2.6 MB of that is SPARQL. Building the engine with `default-features = false` would give a Core-only module of 2.1 MB, if someone needs that. |
| EARL report to the W3C | `cargo run -p shacl-rs-testsuite -- --earl <file>` writes it in the form the reports page reads. Submitting is a pull request to `w3c/data-shapes`; the owner's call. |
| `owl:imports` | Not followed. The engine does no I/O, so this needs a caller-supplied resolver, used by the CLI first. The spec also describes `owl:versionIRI`-aware imports. |
| More input formats | Only Turtle and N-Triples. `oxrdfio` adds RDF/XML, JSON-LD, TriG and N-Quads; named graphs would need a decision on which graph is the data graph. |
| Memory use | About 450 MB for 350k triples (1.3 s), because `oxrdf::Dataset` keeps six indexes. A leaner store behind the `Graph` facade is possible; measure before doing it. |
| XPath regular expressions | `sh:pattern` uses the `regex` crate. The `regexml` crate implements XPath semantics and could go behind a feature if a real case needs back-references. |
| Stricter well-formedness | The compiler is lenient in places (for example, `sh:node` pointing at a property shape is accepted). `sh:shapesGraphWellFormed` is not reported. |
| Spec drift | The Working Drafts change. To update: move the submodule forward, run the suite, fix, update the draft date in `conformance_markdown` in the testsuite crate. |
| Oxigraph 0.6 | Will break the pinned versions. Do it as its own task; the changes should be confined to `rdf.rs`, `io.rs`, `sparql.rs` and the testsuite's canonicalisation call. |
| Result annotations | `sh:resultAnnotation` on SPARQL constraints and validators; see section 4. |
| Query cost | Each execution clones and rewrites the query algebra, and `spareval` re-optimises it. Fine so far (see section 4); if a profile says otherwise, cache the rewritten algebra per shape and bind through a custom function instead of `VALUES`. |

## 9. Known limitations of the current build

- Core and SHACL-SPARQL; everything else is a failure of kind `unsupported`.
- Queries see one graph, the data graph, as the default graph. There are no
  named graphs and the shapes graph cannot be queried.
- An IRI that starts with `urn:x-shacl-rs:bnode:` in a query is read by the
  SPARQL evaluator as a blank node (section 4).
- `sh:detail` is produced for `sh:node`, `sh:and`, `sh:or`, `sh:someValue`,
  `sh:memberShape` and `sh:reifierShape`, not for `sh:not`, `sh:xone` or
  qualified value shapes.
- Generated messages are English only.
- Inline (blank-node) shapes appear in reports under random labels, different
  on every run.
- Building the engine crate alone for `wasm32-unknown-unknown` does not work
  any more: the random-number backend is configured for a JavaScript host, and
  the matching dependency lives in `shacl-rs-js`. Build that crate instead.
- `cargo build --workspace` needs a Python 3 installation, because the Python
  binding crate links against it.
