# Roadmap and handoff

This file is for whoever continues the work, person or agent. It says where
the project stands, what was decided and should not be reopened, how to work in
the repository, and what to build next, in order, with the facts already
gathered for each step.

Last updated 2026-12-02, after M7. Read [README.md](README.md) first for what
the project is and how to run it.

## 1. Where things stand

| Milestone | Scope | State |
| --- | --- | --- |
| M0 | Workspace, RDF 1.2 graph facade, W3C test harness | Done |
| M1–M2 | SHACL 1.2 Core validation, command-line tool | Done: 174 of 174 Core tests |
| M2b | Generated result messages, `sh:detail`, JSON report | Done |
| M3 | WebAssembly/JavaScript and Python packages | Done: both match the native engine on all 287 validate cases |
| M4 | SHACL-SPARQL | Done: all 94 tests of SPARQL validation and the SPARQL node expressions |
| M5 | Node expressions | Done: all 284 node expression tests and the 5 custom SPARQL function tests |
| M6 | Inference rules, UI ordering | Done: all 48 inference rule tests and the 4 UI ordering tests |
| M7 | SPARQL-RL text rules language | Done: all 367 tests of the SPARQL-RL suite |
| M8 | Dynamic SHACL | Not started; last, by the owner's decision |

The W3C suite's main manifest has 609 tests, and all of them pass
(`CONFORMANCE.md` has the per-folder table):

| Test type | Count | Passing | Notes |
| --- | ---: | ---: | --- |
| `sht:Validate` requiring Core | 174 | 174 | |
| `sht:Validate` in `sparql/` | 99 | 99 | |
| `sht:Validate` in `node-expr/constraints` | 8 | 8 | |
| `sht:EvalNodeExpr` | 276 | 276 | 6 of them by value, see section 5 |
| `sht:Infer` and `sht:Validate` in `inference-rules/` | 48 | 48 | 42 and 6 |
| `sht:EvalOrder` in `ui/` | 4 | 4 | all still `sht:proposed` |

The SPARQL-RL suite has a root manifest of its own, with 367 tests, and all of
them pass (section 7):

| Test type | Count | Passing |
| --- | ---: | ---: |
| `srlt:RulesPositiveSyntaxTest`, `srlt:RulesNegativeSyntaxTest` | 212 | 212 |
| `srlt:RulesPositiveWellFormednessTest`, `...Negative...` | 59 | 59 |
| `srlt:RulesPositiveStratificationTest`, `...Negative...` | 21 | 21 |
| `srlt:RulesEvalTest` | 75 | 75 |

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
  rules. Dynamic SHACL comes last, after everything else on this roadmap
  (decided 2026-12-02). Each milestone ends with a measured pass count and a
  local commit.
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
   `rdf.rs` also wraps `oxiri` (IRI resolution, for SPARQL-RL's `BASE`).
2. **Compile once, validate many times.** `compile.rs` turns a shapes graph
   into the immutable model in `ir.rs`. Adding a constraint component means: a
   `ConstraintKind` variant, a block in `Builder::constraints`, a validator in
   `validate/components.rs`, and a line in `message.rs`. Queries are parsed
   and checked at compile time; only values insertion happens per execution.
   Node expressions are compiled too (`ir::Expr`); the one that is compiled
   later is an expression handed to `Shapes::expression`.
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
   lists what is expected not to pass, with reasons. It is empty since M6.
   If a suite update brings tests that do not pass, list them by exact id
   with the reason, or a new folder by its path. The comparison code has negative controls in
   `tests/compare_controls.rs`; extend them when the comparison changes.
8. **Bindings stay thin and identical.** Both return the structure of
   `ValidationReport::to_json`. A new option goes into `Options`, then into
   the CLI, `shacl-rs-js` and `shacl-rs-py` (plus the `.pyi` stub and the
   TypeScript block), and into the binding tests. A new result field or
   failure kind needs the same two type declarations updated. `infer`
   follows the same rule: both packages return `triples` (from
   `report::triples_to_json`) and `turtle`. So do `inferRules` /
   `infer_rules` and the `RuleSet` class for SPARQL-RL.
9. **One commit per finished step**, with a short, plain message: one line
   that says what was added. No milestone label, no description and no
   co-author line (the owner's preference, 2026-12-02). Regenerate
   `CONFORMANCE.md` in that commit.
10. **The engine builds without SPARQL.** `sparql_off.rs` stands in for
    `sparql.rs` when the cargo feature `sparql` is off, with the same items,
    so no other module needs `cfg`. Run
    `cargo test -p shacl-rs --no-default-features` after touching either.
    That includes `RuleQuery`, which SPARQL-RL evaluates rule bodies with.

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
| `sht:SPARQLCustomFunctions` | 5 | functions 5 | M5, all pass |
| `sht:Core` | 1 | scope-interactions 1 | Passes |

The 5 custom-function tests pass since M5 (section 5).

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
  running and for `?failure = true`. `FROM`, and function IRIs that are
  neither casts nor declared in the shapes graph, are `Unsupported`.
- **Feature flags** of the SPARQL crates: `sparql-12`, `sep-0006` (LATERAL,
  required) and `sep-0002` (dates, times and durations in expressions).
- **WebAssembly.** `spareval` reads the clock on every execution, so
  `shacl-rs-js` enables `oxsdatatypes/js` for wasm. The module grew from 2.1
  to 4.7 MB (1.2 MB gzipped); it is 4.9 MB after M5 and 5.1 MB after M6.

Left out on purpose:

- Result annotations (`sh:resultAnnotation`): optional in the specification,
  no tests. They would need a field on `ValidationResult` for extra
  property/value pairs.
- `sh:labelTemplate`, and checking parameter values against the constraints
  on their `sh:parameter` declaration (the specification says "MAY").
- `SERVICE`: refused, which the specification allows.

## 5. Done: M5, node expressions

The function library of SHACL 1.2 Node Expressions, custom functions,
`sh:expression`, `sh:nodeByExpression`, and SPARQL functions declared in the
shapes graph. An expression can be evaluated on its own with
`Shapes::expression` and `shacl_rs::evaluate`.

**Tests.** All 284 tests under `node-expr/` pass (276 `sht:EvalNodeExpr`, 8
`sht:Validate`), and the 5 `sparql/functions` tests. Six of them pass only
because the runner compares `xsd:decimal` literals by value: the suite
expects `4.0` or `00` where the SPARQL engine writes `4` and `0`.
`CONFORMANCE.md` lists them under "Passing by value", and `TestRun::by_value`
marks them. One of the published implementation reports fails four of the
same tests, presumably for the same reason, so this may be worth raising
with the Working Group rather than keeping forever.

How it is built, for whoever changes it:

- **Where.** `compile/expr.rs` (syntax, function declarations, the two
  constraint components), `validate/expr.rs` (evaluation, the query engine of
  a run), the lower half of `sparql.rs` (`Engine`, `SparqlFunction`,
  aggregates, ordering). Adding a function means: an `Expr` variant, an arm in
  `ExprCompiler::built_in`, an arm in `Run::eval_function` that calls a small
  method, and its key in `NAMED_KEYS`.
- **Syntax.** A blank node without triples is the empty expression (also at
  `sh:targetNode`: such a node is no longer a target). Otherwise exactly one
  of its properties must be the key of a function, and it must have no
  properties the function does not have; `rdf:type` is tolerated. A blank
  node that contains itself, or nesting beyond 128 levels, is ill-formed.
- **Scope.** `Scope` is one of: nothing, named variables (`shnex:var`), the
  evaluated arguments of a list parameter function (`shnex:arg 0`), or the
  argument expressions of a named parameter function (`shnex:arg ex:p`,
  evaluated with an empty scope each time it is read). A function body sees
  only its arguments, never the variables of its caller.
- **Arguments of list parameter functions** are evaluated to at most one node
  each. A failure of the evaluation (kinds `nodeExpression` and `sparql`)
  becomes the state of that argument, because `sparql:coalesce`,
  `sparql:if`, `sparql:bound` and the two logical connectives go on without
  it; any other failure (unsupported, ill-formed, a limit) always ends the
  evaluation.
- **`sparql:` functions, `shnex:min`/`max`/`sum`, `shnex:orderBy`** build a
  small query algebra over a `VALUES` table and run it on the SPARQL engine,
  so they have SPARQL's semantics by construction. `sparql:sameValue` is
  mapped to `=`. `evaluate_expression` of `spareval` is not used: it needs
  `sparopt` types, and cannot take blank nodes.
- **Queries see the scope.** `Query` records which variables it assigns with
  `AS` or `VALUES`; pre-binding one of them is refused when the query runs,
  because the scope is only known then. `$this` is still checked at compile
  time.
- **Declared SPARQL functions.** `Run::engine` registers one closure per list
  parameter function. A closure owns clones of the data graph, the
  `Arc<Compiled>` and the options, and starts a `Run` of its own, 8 levels
  deep at most. A failure in there that is more than an evaluation error is
  put in `Run::pending` and raised by `Run::query` when the query returns,
  since the query itself only sees an error. The evaluator does not call a
  function with an argument in error, so `Query::parse` wraps the arguments
  of optional parameters in `COALESCE(arg, <urn:x-shacl-rs:unbound>)`.
- **Zero-length paths.** `spareval` matches `<a> ex:p* ?x` only if `<a>` is a
  subject or object in the graph; SPARQL says `?x = <a>` regardless.
  `Query::run` adds the missing solution for paths with a constant or
  pre-bound end (`zero_length` in `sparql.rs`). `langLabelCount-example`
  needs it.
- **Derived values.** `shnex:pathValues ex:p` adds `sh:values` and
  `sh:defaultValue` of the property shapes for `ex:p` (`Compiled::derived`)
  for which the node is a focus node. "Is a focus node" is decided as: a
  target of the property shape, or of a node shape that has it as
  `sh:property` (`Compiled::parents`). Property shapes reached through
  `sh:node`, `sh:and` or a nested property shape are not found.
- **Deep copies.** `sh:sourceConstraint` of `sh:expression` comes with the
  triples that describe a blank node
  (`ValidationResult::source_constraint_triples`), under the blank node's
  label in the shapes graph, as the specification asks. For `sh:sparql` the
  specification names the node only, so nothing is copied. The test runner
  compares a blank source constraint by its description if it has one, and
  as the very node otherwise. The JSON report only has the term.
- **Depth.** `Run::eval` shares `Run::depth` with the shapes, so
  `Options::max_depth` bounds both together; `eval_function` keeps each arm a
  call so that frame stays small.

Left out on purpose:

- **Dynamic SHACL** (optional in the specification, no tests): any Core
  parameter as an expression. It is milestone M8, the last one; see
  section 8.
- `evaluate` in the command-line tool and the two binding packages.
- Checking arguments against the `sh:parameter` declarations of a custom
  function; the specification says they are documentation, apart from
  `sh:optional`.

## 6. Done: M6, inference rules and UI ordering

SHACL 1.2 Inference Rules: `sh:rule` and global rules, `sh:TripleRule`,
`sh:SPARQLRule`, SPARQL rule templates, conditions, `sh:layer`, `sh:order`,
`sh:runOnce`, `sh:expectedPredicate`, temporary triples, rule sets, and the
two rule entailment regimes of `sh:entailment`. The entry point is
`shacl_rs::infer`, which returns the inferred triples as a `Graph`; it is in
the CLI (`shacl-rs infer`) and in both binding packages. From SHACL 1.2 UI,
the three orderings the suite tests, in `shacl_rs::ui`.

**Tests.** All 48 tests under `inference-rules/` pass (42 `sht:Infer`, 6
`sht:Validate`) and the 4 `sht:EvalOrder` tests under `ui/`, which are all
still marked `sht:proposed`. That makes 609 of 609 for the main manifest.
`crates/shacl-rs/tests/rules.rs` and `tests/ui.rs` cover what the suite
leaves open.

How the test types are compared, since no README of the suite defines it for
`sht:Infer`:

- `sht:Infer`: `mf:result` is a list of three-member lists, the IRI of a file,
  or `sht:Failure`. The expected triples and the inferred triples (those the
  data graph does not have) are compared as graphs, by canonicalisation, so a
  blank node that a rule creates matches a blank node of the result by its
  place in the graph. `compare::compare_triples` does it; its negative
  controls are in `tests/compare_controls.rs`. All rules of the shapes graph
  are executed: no test names a rule set in its action.
- `sht:EvalOrder`: the expected list is read into the same `ui::Entry`
  structure the engine returns and compared member by member.
- A failure of kind `unsupported` is still "unsupported" for the runner, even
  where the test expects `sht:Failure`. That is why an unknown rule type and
  an unknown rule processor are a failure of their own kind, `rule`: for
  these, failing is what the specification asks for, not a gap.

How it is built, for whoever changes it:

- **Where.** `compile/rules.rs` (finding rules, rule types, templates, rule
  sets), `validate/rules.rs` (selection, the execution loop, rule execution
  as methods of `Run`), `ir.rs` (`Rule`, `RuleKind`, `RuleSet`), the CONSTRUCT
  form and `RuleScope` in `sparql.rs`, the named graph in `rdf::query`, and
  `ui.rs`. Adding a rule type means: a `RuleKind` variant (or reuse
  `Construct`), a branch in `RuleCompiler::kind`, and an arm in
  `Run::execute_for`.
- **What a rule is.** A node is a rule if it is a value of `sh:rule` or
  `sh:hasRule`, or an instance of `sh:Rule`, `sh:SPARQLRule`, `sh:TripleRule`,
  a rule template or a subclass of these in the shapes graph. The SHACL
  vocabulary is not in the shapes graph, so the three built-in classes are
  named in the code. A subject of `sh:rule` is compiled as a shape; a rule
  with `sh:condition` is not, although `sh:condition` is also a shape
  parameter.
- **Rule types.** For each rule the compiler tries SPARQL rule, then the
  templates, then triple rule, and keeps the first that compiles; with none,
  the first problem, or "no rule type". `Rule::kind` is a `Result`, so the
  problem becomes a failure when the rule is selected for execution, not
  before. Deactivated rules are dropped before that check.
- **The graphs.** `Graph` is copy-on-write (`Graph::insert`, `remove`, both
  crate-private). `Inference` keeps the inference graph and the evaluation
  graph (base plus inferred); the first insert copies the data graph once.
  The evaluation graph changes only between groups of rules of the same
  order, and a `Run` is created per group and dropped before the triples of
  the group are added, so nothing holds on to the old graph and the caches
  of a run (targets, conformance) never see a changed graph.
- **The loop** is the one in the specification: per layer, derived triples,
  one iteration over the run-once rules, then iterations over the others
  until one adds nothing; then the derived triples that no rule inferred are
  deleted, and after the last layer the temporary triples. Evaluation is
  naive: every iteration runs every rule of the layer over the whole graph.
- **Derived triples** reuse `Run::path_values` from M5, so "focus node of the
  property shape" has the same meaning as there (section 5). Since M6 a
  deactivated property shape derives nothing, in `shnex:pathValues` too.
- **CONSTRUCT.** `Form::Construct` parses the query; `Query::construct` runs
  it. The WHERE pattern gets values insertion as in M4, and in addition the
  whole pattern is joined with the one-row table of pre-bound variables, so
  a variable that only the template uses has its value. `Limits` in
  `sparql.rs` says what a query is checked against: for a construct query
  `$PATH` is an ordinary variable, and with nothing pre-bound `MINUS` is
  allowed.
- **`urn:graph:base` and `NOW()`** come from `RuleScope`, which the
  `Inference` creates once and every `Run` hands to its `Engine`. The base
  graph is the only named graph of `rdf::query::QueryDataset`. `spareval`
  reads the clock for every query and offers no way to set it, so the value
  is read once with a query and every `NOW()` of a rule's query is replaced
  by that literal when the query is rewritten for execution.
- **Rule sets.** No rule set given means the default rule set: all rules,
  and the `sh:ruleProcessor` of any rule set of the graph is a failure
  (`ruleProcessor-unknown-at-ruleset` needs at least the sets that hold the
  rules). With rule sets given, they are followed through
  `sh:includesRuleSet`, and their processors count.
- **Entailment.** `validate` and `validate_node` call
  `validate::rules::entailment`; with `sh:entailment` values they run the
  rules and validate the evaluation graph. `sh:RulesEntailment` among the
  values means all rules. A value that is neither that nor a rule set is
  `Unsupported`.
- **UI ordering** reads the shapes graph directly, not the compiled model:
  it needs `sh:order`, `sh:group` and the `shui:` properties, which
  validation does not look at.

Left out on purpose:

- `sh:sourceRule` (optional): recording which rule produced a triple. It
  needs the rule kept per inferred triple, and reifier triples that rules
  must not see.
- Rule processors: any `sh:ruleProcessor` is a failure, as the
  specification requires of an engine that does not know the processor.
- Incremental (semi-naive) evaluation; see section 9.
- Rule problems in `Shapes::diagnostics`, which lists shapes only.
- From SHACL UI, everything but the three orderings. Ties are broken by
  identifier instead of label, and `shui:hidden` is not applied.

## 7. Done: M7, SPARQL-RL

SPARQL 1.2 RL (`vendor/data-shapes/sparql12-rl/`), the text language
`RULE { head } WHERE { body }`: triple patterns with everything Turtle 1.2
and SPARQL 1.2 can write, `FILTER`, `NOT`, `SET`, `GROUP` with `COUNT`,
`MIN`, `MAX` and `SUM`, `DATA` blocks, `NOT GROUND` and `WHERE GROUND`,
well-formedness, stratification and evaluation. It is the module
`shacl_rs::srl` (`RuleSet::parse`, `srl::infer`), `shacl-rs infer --rules`
in the CLI, and `RuleSet` with `inferRules` / `infer_rules` in the two
binding packages. The owner asked for it on 2026-12-02.

A rule set is a document of its own. It has nothing to do with a shapes
graph: `sh:rule` and `Shapes` are M6, and the two do not call each other.

**Tests.** All 367 tests of `tests/sparql-rl/manifest-sparql-rl.ttl` pass.
The manifests define 369: `eval-bnodes-04` is commented out, and
`eval2/eval-assign-01` is defined but not listed in `mf:entries`.
`crates/shacl-rs/tests/srl.rs` covers what the suite leaves open, and the
suite was checked against nine deliberate breakages of the engine, each of
which made the tests one would expect fail.

How the test types are judged (the suite's README says what each tests):

- A syntax, well-formedness or stratification test names a rule set. A
  negative test passes if `RuleSet::parse` rejects it at exactly that stage
  (`srl::ErrorKind`). A positive test passes if it is accepted, or rejected
  at a later stage: a positive syntax test says nothing about
  well-formedness. Rejected at an earlier stage, it fails.
- An evaluation test passes if the inference graph is isomorphic to the
  graph at `mf:result`, with `compare::compare_triples` from M6.
- The tests are named by their IRI below `https://w3c.github.io/rdf-tests/`,
  which the EARL report has to use; the id in the runner is
  `sparql-rl/<folder>/<name>`. `run_srl_suite` runs them, `cargo test` and
  `CONFORMANCE.md` show them after the main manifest, and `--srl-earl`
  writes their report.

How it is built, for whoever changes it:

- **Where.** `srl/lexer.rs` (terminals), `srl/parser.rs` (the grammar),
  `srl/ast.rs` (the abstract syntax), `srl/check.rs` (well-formedness,
  dependencies, stratification), `srl/mod.rs` (the public types and the
  evaluation loop), and `RuleQuery` in `sparql.rs` (a rule body as algebra).
- **The parser** is hand-written, recursive descent, one function per
  production or group of productions of `sparql-rl-grammar.bnf`. No parser
  generator, and not `spargebra`'s parser: the syntax tests need the
  grammar exactly, and the language is not a subset of SPARQL (`NOT`,
  `SET`, `GROUP ... [ ]`, `:=`, `DATA`, literals as subjects). The lexer
  turns the whole text into tokens first and takes the longest match, as
  the grammar asks: `<<(` before `<<`, `-1` as one number, `123.` as a
  number and a dot. That is why `?x +1` is an addition (the parser reads a
  signed number after an operand as one), as in SPARQL.
- **Abbreviations are expanded by the parser.** Collections, blank node
  property lists, reified triples, annotations and paths become plain
  triples in the abstract syntax, so everything after the parser sees a
  head as a list of triple templates and a body as a list of rule elements,
  which is how the specification is written. The three areas that write
  triples (data, templates, patterns) share the parser functions and differ
  by `Mode`. A path `:p/^:q` becomes a chain of triple patterns through
  blank nodes.
- **Blank nodes** are numbered per scope: all `DATA` blocks of a document
  share one, each head has one, each body has one, and each group pattern
  has its own labels, because a group pattern only sees the group keys. In
  a body they become variables named `bnode.<n>`, which no variable of a
  rule can be called. In a head each stands for a new blank node per
  solution.
- **The syntax is symmetric** (a literal or a triple term can be a
  subject), RDF is not. `ast::Node` can hold such triples; a pattern with
  one matches nothing, and a data triple or instantiated template that is
  not an RDF triple is left out (`srl::instantiate`).
- **Well-formedness** is the definition of the specification, as two sets
  per sequence of elements: in scope and in use (`check::sequence`). Blank
  nodes take no part in it.
- **Dependencies** are found by unification of a triple pattern with a
  triple template (`check::matches`), with the variables of the two kept
  apart, an occurs check, and a blank node of a template as a constant that
  only a variable of the pattern can match. A dependency is closed if the
  pattern is in a `NOT` or `GROUP`, or the rule runs once; `WHERE GROUND`
  rules and `NOT GROUND` patterns depend on nothing. Stratification is the
  algorithm of the specification, which fails when a rule would have to be
  higher than there are rules.
- **Evaluation** turns each rule body into SPARQL algebra once per
  evaluation (`RuleQuery::new`) and runs it as a query over the evaluation
  graph. The elements are applied in order to the pattern built so far: a
  triple pattern is a join, `FILTER` a filter, `NOT` a filter on
  `NOT EXISTS`, `SET` an `Extend` under a filter on `BOUND`, which drops
  the solutions where the expression is an error. `GROUND` wraps the triple
  patterns in `GRAPH <urn:graph:base>`, the named graph that M6 added.
- **`GROUP`** is `Lateral(pattern so far, Project(Filter(Group)))`. The
  projection to the keys and the aggregation variables is what makes it
  right: `spareval` gives the right side of a lateral join the solution of
  the left side, and its projection passes on only the projected variables,
  so the group pattern is evaluated with the keys in place and nothing
  else, as the specification says. A plain join would be wrong where a key
  has its value from outside the group pattern (`eval-group-11`, `-12`).
  The filter on `BOUND` of the aggregation variables drops a group with an
  error in an aggregation (`MIN` of nothing, `SUM` of a string).
- **The head** is instantiated by the engine, not by a `CONSTRUCT`: the
  query projects the variables of the head, and is `DISTINCT` unless the
  head has a blank node, where equal solutions must stay apart.
- **The loop** (`srl::infer`) is the one of the specification: `DATA`
  triples first, then per layer the rules that run once, then the general
  rules until none is pending. A general rule is pending again when a rule
  it depends on, by the dependency graph, has inferred a triple. That is
  safe because nothing else can change what its body matches; it means the
  dependency analysis must not miss a dependency.
- **`NOW()`** is replaced by the literal of `RuleScope` when the algebra is
  built, as in M6.
- **Errors.** `RuleSet::parse` returns `srl::Error` with the stage that
  failed and, for syntax, line and column. `From<srl::Error> for Failure`
  gives kind `rule`, or `unsupported` for `IMPORTS`, so the bindings need no
  new kind. In the bindings a syntax error is a parse error with source
  `rules`, like a syntax error in data or shapes.

Left out on purpose:

- `IMPORTS`. It is parsed, and a rule set with it is rejected as
  unsupported, which is what the specification asks of a processor without
  imports. The engine does no I/O; see section 9.
- The `query` operation of the specification (matching a goal pattern
  after inference). `infer` and a SPARQL engine do the same.
- Functions called by an IRI other than the XSD casts: unsupported, and
  only found when the rule set is evaluated, since a syntax test may use
  any IRI.
- Semi-naive evaluation; see section 9.
- The `VERSION` label is read and ignored, whatever it says.
- A check that a blank node label is not used in two parts of a body, which
  the specification mentions as an expectation from SPARQL without making
  it a rule.

## 8. Next, and last: M8, Dynamic SHACL

The owner decided on 2026-12-02 that this is done, and that it is done last.
With M7 done, it is what is left.

**What it is.** A dialect defined in the "Dynamic SHACL" section of the Node
Expressions document (`vendor/data-shapes/shacl12-node-expr/`), optional for
a processor. The parameter of a constraint can be a node expression, which
is evaluated for each focus node with an empty scope; its output nodes are
the value of the parameter for that focus node. The two examples of the
specification:

```turtle
sh:minInclusive [ shnex:if [ sparql:equals ( [ shnex:pathValues ex:country ] ex:USA ) ] ;
                  shnex:then 35 ; shnex:else 18 ] .
sh:in [ shnex:pathValues ( ex:country ex:stateCode ) ] .
```

- **Which parameters.** All but those whose value may be a blank node
  already (`sh:node`, `sh:property`, `sh:qualifiedValueShape` and the like):
  there a blank node is a shape, not an expression.
- **List-taking parameters** (`sh:in`, `sh:class`, `sh:datatype`, …): the
  output nodes are the members, in order. A blank node that is a SHACL list
  is already a list expression of constants, so the two readings agree for
  lists of constants; decide what a list with a blank-node member means.
- **Other parameters** need exactly one output node.
- **Failures.** An evaluation failure, zero or several nodes for a parameter
  that takes one, or a computed value that breaks the syntax rule of the
  parameter (a `sh:minInclusive` that is not a literal).

**What it takes in this engine.**

- Today `Builder::constraints` reads each parameter into a typed
  `ConstraintKind` at compile time and reports a blank node as ill-formed.
  For M8, a parameter whose value is a blank-node expression has to stay an
  `Expr`, and the typed value has to be built per focus node. One way that
  keeps the validators as they are: a `ConstraintKind::Dynamic` that holds
  the component, the `Expr` per parameter and the constant parameters, and
  that `Run` turns into an ordinary `Constraint` for the focus node by
  running the same parsing code `Builder::constraints` uses, then executes.
  That needs the parameter parsing split from the `Builder` so it can run
  on computed terms and return a `Failure` instead of recording a problem.
- Components with several parameters (`sh:pattern` with `sh:flags`,
  qualified counts, `sh:closed` with `sh:ignoredProperties`) can have some
  dynamic and some constant.
- `sh:pattern` compiles a regular expression; computed patterns should be
  cached per run.
- Reifier-based settings (`sh:severity`, `sh:message`, `sh:deactivated` on
  the parameter triple) and generated messages have to keep working;
  messages should show the computed value.
- Leave `sh:path`, targets and the shape-valued parameters alone.
- An option to switch the dialect off is worth considering: with it on, a
  blank node at a parameter that used to be a syntax error becomes an
  expression, or an ill-formed expression.

**Tests.** The W3C suite has none, so write them in
`crates/shacl-rs/tests/`: the two examples of the specification, each kind
of failure, and one constraint component of every parameter type. Check
whether the suite has gained tests by then.

## 9. Other open items

Not tied to a milestone. Roughly by value.

| Item | Notes |
| --- | --- |
| Use the WebAssembly package in the owner's SHACL playground | `~/shacl-playground` currently runs pySHACL in Pyodide. Build with `wasm-pack build --target web`; the report object is plain data. Ask before changing that project. |
| LICENSE files | Blocked on the copyright holder decision (section 2). `wasm-pack` and `maturin` both warn about their absence. |
| Continuous integration | None yet. Needs: native tests, clippy, fmt, `scripts/test-js.sh`, `scripts/test-python.sh`, with the submodule checked out. |
| Publishing | crates.io name `shacl-rs` was free on 2026-12-01; `shacl` is taken. The npm package is named `shacl-rs-js` by `wasm-pack` (from the crate name) and would need renaming. PyPI name not checked. Wheels are abi3 (CPython 3.9+), built only for this machine so far. |
| Smaller WebAssembly module | `wasm-opt` is switched off in `crates/shacl-rs-js/Cargo.toml` because `wasm-pack` could not download it here. The module is 5.2 MB (1.3 MB gzipped) without it; about 2.7 MB of that is SPARQL. Building the engine with `default-features = false` would give a Core-only module of 2.1 MB, if someone needs that. |
| EARL report to the W3C | `cargo run -p shacl-rs-testsuite -- --earl <file>` writes it in the form the reports page reads, and `--srl-earl <file>` the one for SPARQL-RL, which goes into `shacl12-test-suite/reports/sparql-rl/` (one report is there, from another implementation, as a model). Submitting is a pull request to `w3c/data-shapes`; the owner's call. With 609 of 609 and 367 of 367 it is worth asking again. |
| Faster rule execution | Evaluation is naive (section 6): about 4 s for the six RDFS rules of the suite on 90k triples, which infer 345k. Semi-naive evaluation needs the triples of the last iteration as a graph of their own that queries can join against; for triple rules and shape rules, re-executing only for focus nodes whose neighbourhood changed is the simpler win. Measure first. |
| Faster SPARQL-RL | Also naive (section 7): a rule that is pending is run on the whole graph, and every run prepares its query again. About 6 s for the closure of a 300-step chain (45k triples, one step per iteration), about 2 s for four RDFS-style rules inferring 230k triples from 40k. Semi-naive evaluation is the same idea as above; the dependency graph is already there to say which patterns can match new triples. |
| `IMPORTS` in SPARQL-RL | Rejected as unsupported. Like `owl:imports` below, it needs a resolver that the caller supplies; the CLI could resolve local files. The specification wants each rule set imported once and an error for one that cannot be read. |
| SPARQL-RL cases for the bindings | The two scripts compare every W3C validate case with the native engine, but not the SPARQL-RL evaluation tests; the bindings have their own small tests of `inferRules` / `infer_rules`. Exporting the evaluation cases as `--cases` does for validation would close that. |
| `<` next to an IRI-like run in SPARQL-RL | `FILTER(?a<?b&&?c>?d)` without spaces reads `<?b&&?c>` as an IRI, because the lexer takes the longest match without knowing the context. The grammar has that ambiguity; with a space after `<` there is none. A parser that asks the lexer for a token by context would remove it. |
| The limits of rule execution | `Options::max_rule_iterations` is 1000 and `max_inferred_triples` one million by default, chosen without data. A chain of 1000 steps that a rule follows one step per iteration hits the first; a large closure hits the second. Raise the defaults if real use shows they are in the way. |
| `sh:sourceRule` | Optional in the specification; see section 6. |
| Rules in `Shapes::diagnostics` | A rule that cannot be executed is only reported when it is selected for execution. Listing rules needs `Diagnostic` to say whether it is about a shape or a rule, in the two bindings too. |
| More of SHACL UI | Only the orderings exist. Label resolution would give the tie-breaking the specification suggests; `shui:hidden` needs a data graph and a focus node. Its conformance section is still marked TODO upstream. |
| `owl:imports` | Not followed. The engine does no I/O, so this needs a caller-supplied resolver, used by the CLI first. The spec also describes `owl:versionIRI`-aware imports. |
| More input formats | Only Turtle and N-Triples. `oxrdfio` adds RDF/XML, JSON-LD, TriG and N-Quads; named graphs would need a decision on which graph is the data graph. |
| Memory use | About 450 MB for 350k triples (1.3 s), because `oxrdf::Dataset` keeps six indexes. A leaner store behind the `Graph` facade is possible; measure before doing it. |
| XPath regular expressions | `sh:pattern` uses the `regex` crate. The `regexml` crate implements XPath semantics and could go behind a feature if a real case needs back-references. |
| Stricter well-formedness | The compiler is lenient in places (for example, `sh:node` pointing at a property shape is accepted). `sh:shapesGraphWellFormed` is not reported. |
| Spec drift | The Working Drafts change. To update: move the submodule forward, run the suite, fix, update the draft date in `conformance_markdown` in the testsuite crate. |
| Oxigraph 0.6 | Will break the pinned versions. Do it as its own task; the changes should be confined to `rdf.rs`, `io.rs`, `sparql.rs` and the testsuite's canonicalisation call. |
| Result annotations | `sh:resultAnnotation` on SPARQL constraints and validators; see section 4. |
| Expression evaluation in the CLI and the bindings | `shacl_rs::evaluate` is Rust only. A `shacl-rs eval` command, `Shapes.evaluate` in JavaScript and Python (rule 8: both, with the type declarations and binding tests). |
| Decimal lexical forms in the node expression tests | Six tests expect `4.0`-style decimals; see section 5. Either raise it upstream or decide to write decimals that way. |
| Derived values through `sh:node` | `shnex:pathValues` only finds property shapes one `sh:property` step below a shape with targets; see section 5. |
| Query cost | Each execution clones and rewrites the query algebra, and `spareval` re-optimises it. Fine so far (see section 4); if a profile says otherwise, cache the rewritten algebra per shape and bind through a custom function instead of `VALUES`. |

## 10. Known limitations of the current build

- Core, SHACL-SPARQL, node expressions, inference rules and SPARQL-RL. Custom
  targets (`sh:target`) and entailment regimes other than the rules of the
  shapes graph are a failure of kind `unsupported`.
- SPARQL-RL: no `IMPORTS`, no functions called by an IRI except the XSD
  casts, naive evaluation, and one limit, `max_inferred_triples`. A rule set
  is not connected to a shapes graph: validation does not evaluate it, and
  `sh:entailment` cannot name it. To validate what it infers, validate the
  union of the data and the inference graph.
- Rules: no rule processors, no `sh:sourceRule`, naive evaluation, and two
  limits that end the execution with a failure (section 9).
- Without `sh:entailment` in the shapes graph, validation does not execute
  rules; call `infer` and validate the union if that is what is wanted.
- Dynamic SHACL is not implemented (it is M8): a blank node as the value of
  a Core parameter such as `sh:minInclusive` is ill-formed, not an
  expression.
- A build without the `sparql` feature reports the `sparql:` functions,
  `shnex:min`, `shnex:max`, `shnex:sum`, `shnex:orderBy`, SPARQL rules,
  rule templates and the evaluation of SPARQL-RL rules as unsupported.
- Queries see one graph, the data graph, as the default graph. The shapes
  graph cannot be queried, and the only named graph is `urn:graph:base` in
  the queries of rules.
- A SPARQL function declared in the shapes graph is not called with an
  argument that is a blank node, and the IRI `urn:x-shacl-rs:unbound` as an
  argument means "no value".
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
