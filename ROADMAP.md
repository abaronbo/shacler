# Roadmap and handoff

This file is for whoever continues the work, person or agent. It says where
the project stands, what was decided and should not be reopened, how to work in
the repository, and what to build next, in order, with the facts already
gathered for each step.

Last updated 2026-12-02. Read [README.md](README.md) first for what the project
is and how to run it.

## 1. Where things stand

| Milestone | Scope | State |
| --- | --- | --- |
| M0 | Workspace, RDF 1.2 graph facade, W3C test harness | Done |
| M1–M2 | SHACL 1.2 Core validation, command-line tool | Done: 174 of 174 Core tests |
| M2b | Generated result messages, `sh:detail`, JSON report | Done |
| M3 | WebAssembly/JavaScript and Python packages | Done: both match the native engine on all 287 validate cases |
| M4 | SHACL-SPARQL | Not started |
| M5 | Node expressions | Not started |
| M6 | Inference rules, UI ordering | Not started |
| M7 | SPARQL-RL text rules language | Not started, optional |

The W3C suite's main manifest has 609 tests. Their state today
(`CONFORMANCE.md` has the per-folder table):

| Test type | Count | Passing | Needed for the rest |
| --- | ---: | ---: | --- |
| `sht:Validate` requiring Core | 174 | 174 | — |
| `sht:Validate` in `sparql/` | 99 | 0 | M4 (94), M5 (5); see section 4 |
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
- **Foundation.** The Oxigraph crates (`oxrdf`, `oxttl`, and for M4 onward
  `spargebra`, `sparopt`, `spareval`), pinned to exact versions. Not the
  `oxigraph` store crate, and not a home-made RDF stack.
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
   types; this rule keeps that upgrade inside one file.
2. **Compile once, validate many times.** `compile.rs` turns a shapes graph
   into the immutable model in `ir.rs`. Adding a constraint component means: a
   `ConstraintKind` variant, a block in `Builder::constraints`, a validator in
   `validate/components.rs`, and a line in `message.rs`.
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
   TypeScript block), and into the binding tests.
9. **One commit per finished step**, message ending with the co-author line
   used in the existing history. Regenerate `CONFORMANCE.md` in that commit.

Where to read the specifications: the submodule has them as HTML, for example
`vendor/data-shapes/shacl12-core/index.html`, `shacl12-sparql/`,
`shacl12-node-expr/`, `shacl12-inference-rules/`, `shacl12-ui/`,
`sparql12-rl/`. They are large; strip the tags and the JSON-LD copies of the
examples before reading. The tests are the tie-breaker when the text is
unclear, and `shacl12-test-suite/tests/*/README.md` documents the newer test
types.

## 4. Next: M4, SHACL-SPARQL

**Goal.** `sh:sparql` constraints, SPARQL-based constraint components, and the
two SPARQL node expressions used as targets.

**Tests.** The `sparql/` folder holds 100 tests. The W3C reports page groups
tests by the conformance class each one states with `mf:requires`, not by
folder, so the numbers differ from the folder table in `CONFORMANCE.md`:

| `mf:requires` | Tests | Where | Milestone |
| --- | ---: | --- | --- |
| `sht:SPARQLValidation` | 89 | component 7, node 13, pre-binding 13, property 2, scope-interactions 54 | M4 |
| `sht:SPARQLNodeExpr` | 5 | node 1, property 3, targets 1 | M4 |
| `sht:SPARQLCustomFunctions` | 5 | functions 5 | M5, they build on node expressions |
| `sht:Core` | 1 | scope-interactions 1 | Passes already |

So M4 is 94 tests: the 89 of "SPARQL Validation" on the reports page plus the
5 that need `sh:SelectExpression` or `sh:SPARQLExprExpression`.

**Dependencies to add** behind a cargo feature `sparql` on the engine (default
on): `spargebra`, `sparopt`, `spareval`, same exact-pinned family as `oxrdf`,
with their `sparql-12` and `sep-0006` features. Check that the WebAssembly
build still works and note the size.

**Do this first: a spike on pre-binding.** It is the main risk. SHACL defines
pre-binding of `$this` and friends as *values insertion*: every basic graph
pattern, path pattern and `GRAPH ?var` pattern is joined with a one-row table
of the pre-bound variables. Reading `spareval` 0.2.9 showed that its own
`PreparedQuery::substitute_variable` is not enough:

- the query is re-optimised without knowing the substitutions, and the
  optimiser folds `BOUND($this)` to false and drops `BIND($this AS ?x)` when no
  pattern binds `$this` (tests `pre-binding-003`, `-004`, `-005`);
- only variables in the SELECT projection can be substituted, which excludes
  component parameters and `$value`;
- a pre-bound variable hidden inside a sub-select is not restricted;
- `VALUES` cannot carry a blank node, and about half of `scope-interactions`
  use blank focus nodes.

Planned design, to be confirmed by the spike on the 13 `pre-binding` tests and
a handful of `scope-interactions`:

1. Parse each query once at compile time, with prefixes from `sh:prefixes` /
   `sh:declare` (falling back to any `sh:ShapesGraph` declarations, a 1.2
   change).
2. Reject at compile time, as a failure: any `MINUS`; `VALUES` or `AS` on a
   pre-bound variable; `SERVICE`; `$PATH` outside predicate position; a
   `sh:select` that does not project `$this`.
3. Rewrite `$PATH`: a triple pattern whose predicate is `$PATH` becomes a path
   pattern built from the shape's `Path` (add a `Path → PropertyPathExpression`
   conversion in `path.rs`).
4. Rewrite the algebra so every BGP (including the empty group), path and
   `GRAPH ?var` is joined with the binding table.
5. Per focus node, fill the table: IRIs, literals and triple terms as a
   one-row `VALUES`; blank nodes through a zero-argument custom function
   registered on the evaluator for that execution.
6. Fallback if the plans are poor: `substitute_variable` with optimisation off
   and every projection widened with the pre-bound variables.

**Result mapping** (from the spec and `scope-interactions/REVIEW.md`): the
focus node is always the node being validated; `sh:value` is `?value` or the
value node; `sh:resultPath` is `?path` if it is an IRI, else the shape's path;
messages are `?message` or the declared ones with `{?var}` substitution;
`?failure = true` is a failure. Results carry `sh:sourceConstraint`, which the
harness already compares. Add the field to `ValidationResult`, the RDF and JSON
writers, and both bindings.

**Other 1.2 facts.** `$shapesGraph` and `$currentShape` are gone.
`sh:SPARQLTarget` is gone; targets use `sh:SelectExpression` at
`sh:targetNode`. `sh:severity` works on SPARQL constraints. ASK validators are
best rewritten into one SELECT with `FILTER NOT EXISTS`, as TopQuadrant does.
The data graph is the default graph; `spareval` evaluates over `&oxrdf::Dataset`,
which `Graph` already wraps.

**Where it plugs in.** `compile.rs` currently marks shapes that use
`sh:sparql`, custom component parameters or non-constant node expressions as
`Problem::Unsupported` (see the `UNSUPPORTED` table and `custom_parameters`).
Replace those with real compilation into new `ConstraintKind::Sparql` and
`ConstraintKind::Component` variants. An expected `sht:Failure` in a test
passes only for a real failure, not for `Unsupported`.

**Done when** `sparql/` is green or each remaining test is listed by id with a
reason, the bindings still match native on every case, and `CONFORMANCE.md` is
regenerated.

## 5. Then: M5, node expressions

**Goal.** The node expression function library and the two constraint
components that use it. 284 tests: 276 `sht:EvalNodeExpr` (custom 22, shnex
142, shnex-sparql 112) and 8 validation tests for `sh:expression` and
`sh:nodeByExpression`. Also the 5 `sparql/functions` tests.

- **Engine.** `ir::Expr` has one variant today (`Constant`). Add the `shnex:`
  functions (path values, exists, if, distinct, intersection, concat, remove,
  filterShape, limit, offset, orderBy, flatMap, findFirst, matchAll, count,
  min, max, sum, instancesOf, nodesMatching, conformsToShape, …) and evaluate
  them in `Run::eval`, which already takes the focus node. Output is a list
  where order and duplicates matter; evaluation can fail.
- **Blank nodes.** `Builder::expression` treats a blank node with triples of
  its own as a function call (unsupported today) and one without as a plain
  node. Keep that distinction: Core test `nodeKind-002` depends on it.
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
| Smaller WebAssembly module | `wasm-opt` is switched off in `crates/shacl-rs-js/Cargo.toml` because `wasm-pack` could not download it here. The module is 2.1 MB (0.6 MB gzipped) without it. |
| EARL report to the W3C | `cargo run -p shacl-rs-testsuite -- --earl <file>` writes it in the form the reports page reads. Submitting is a pull request to `w3c/data-shapes`; the owner's call. |
| `owl:imports` | Not followed. The engine does no I/O, so this needs a caller-supplied resolver, used by the CLI first. The spec also describes `owl:versionIRI`-aware imports. |
| More input formats | Only Turtle and N-Triples. `oxrdfio` adds RDF/XML, JSON-LD, TriG and N-Quads; named graphs would need a decision on which graph is the data graph. |
| Memory use | About 450 MB for 350k triples (1.3 s), because `oxrdf::Dataset` keeps six indexes. A leaner store behind the `Graph` facade is possible; measure before doing it. |
| XPath regular expressions | `sh:pattern` uses the `regex` crate. The `regexml` crate implements XPath semantics and could go behind a feature if a real case needs back-references. |
| Stricter well-formedness | The compiler is lenient in places (for example, `sh:node` pointing at a property shape is accepted). `sh:shapesGraphWellFormed` is not reported. |
| Spec drift | The Working Drafts change. To update: move the submodule forward, run the suite, fix, update the draft date in `conformance_markdown` in the testsuite crate. |
| Oxigraph 0.6 | Will break the pinned versions. Do it as its own task; the changes should be confined to `rdf.rs`, `io.rs` and the testsuite's canonicalisation call. |

## 9. Known limitations of the current build

- Only SHACL Core; everything else is a failure of kind `unsupported`.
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
