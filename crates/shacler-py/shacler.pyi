"""Type stubs for the shacler extension module."""

from typing import Any, Literal, Optional, Sequence, Union

Format = Literal["turtle", "ntriples", "trig", "jsonld", "rdfxml"]
"""trig is read into one graph: the default graph and all named graphs are
merged. JSON-LD documents cannot load remote contexts."""
Severity = Literal["violation", "warning", "info"]

__version__: str

class ShaclFailure(Exception):
    """Validation or the execution of rules could not be carried out, so
    there is no result."""

    kind: str
    """'illFormedShapesGraph', 'unsupportedRecursion', 'resourceLimit',
    'nodeExpression', 'sparql', 'rule' or 'unsupported'. The last is also the
    kind when the result cannot be written in the requested `output_format`
    (JSON-LD cannot hold RDF 1.2 triple terms)."""

class ParseError(ValueError):
    """The data, shapes or rules text is not valid."""

    source: Optional[Literal["data", "shapes", "rules"]]
    """None for the error of `check_syntax`."""

class Report:
    """A validation report."""

    @property
    def conforms(self) -> bool: ...
    @property
    def conformance_disallows(self) -> Optional[list[str]]:
        """The severity IRIs that break conformance, or None for the default set."""
    @property
    def results(self) -> list[dict[str, Any]]:
        """The results. Each is a dict with focusNode, resultPath, value,
        severity, sourceConstraintComponent, sourceConstraint, sourceShape,
        messages, generatedMessage and details (nested results)."""
    def to_dict(self) -> dict[str, Any]: ...
    def to_json(self) -> str: ...
    def to_turtle(self) -> str: ...
    def to_text(self) -> str:
        """The report as a readable summary, one block per result."""
    @property
    def output(self) -> str:
        """The report graph in the syntax of the `output_format` argument of
        the call that made it (Turtle by default)."""
    def __len__(self) -> int: ...

class Shapes:
    """A compiled shapes graph."""

    def __init__(
        self, text: str, *, format: Format = "turtle", base_iri: Optional[str] = None
    ) -> None: ...
    def __len__(self) -> int: ...
    def diagnostics(self) -> list[dict[str, Any]]:
        """Shapes that cannot be used: dicts with shape, message, unsupported."""
    def validate(
        self,
        data: str,
        *,
        data_format: Format = "turtle",
        data_base_iri: Optional[str] = None,
        allow_severity: Optional[Sequence[Severity]] = None,
        conformance_disallows: Optional[Sequence[str]] = None,
        subclass_of_in_shapes_graph: bool = False,
        details: bool = True,
        default_messages: bool = True,
        max_depth: int = 256,
        max_rule_iterations: int = 1000,
        max_inferred_triples: int = 1_000_000,
        output_format: Format = "turtle",
    ) -> Report: ...
    def infer(
        self,
        data: str,
        *,
        data_format: Format = "turtle",
        data_base_iri: Optional[str] = None,
        rule_sets: Optional[Sequence[str]] = None,
        subclass_of_in_shapes_graph: bool = False,
        max_depth: int = 256,
        max_rule_iterations: int = 1000,
        max_inferred_triples: int = 1_000_000,
        output_format: Format = "turtle",
    ) -> dict[str, Any]:
        """Executes the inference rules of the shapes graph. See `infer`."""

class RuleSet:
    """A SPARQL-RL rule set, parsed and ready to be evaluated.

    Raises ParseError for a syntax error, and ShaclFailure if a rule is not
    well-formed or the rules cannot be stratified (kind 'rule'), or if the
    document has IMPORTS (kind 'unsupported')."""

    def __init__(self, text: str, *, base_iri: Optional[str] = None) -> None: ...
    def __len__(self) -> int:
        """The number of rules."""
    def infer(
        self,
        data: str,
        *,
        data_format: Format = "turtle",
        data_base_iri: Optional[str] = None,
        max_inferred_triples: int = 1_000_000,
        output_format: Format = "turtle",
    ) -> dict[str, Any]:
        """Evaluates the rule set on a data graph. See `infer_rules`."""

def validate(
    data: str,
    shapes: Union[str, Shapes],
    *,
    data_format: Format = "turtle",
    data_base_iri: Optional[str] = None,
    shapes_format: Format = "turtle",
    shapes_base_iri: Optional[str] = None,
    allow_severity: Optional[Sequence[Severity]] = None,
    conformance_disallows: Optional[Sequence[str]] = None,
    subclass_of_in_shapes_graph: bool = False,
    details: bool = True,
    default_messages: bool = True,
    max_depth: int = 256,
    max_rule_iterations: int = 1000,
    max_inferred_triples: int = 1_000_000,
    output_format: Format = "turtle",
) -> Report:
    """Validates data against shapes. Raises ParseError for invalid input
    text and ShaclFailure if validation cannot be carried out.

    If the shapes graph asks for it with sh:entailment, its inference rules
    are executed first, and the data is validated together with what they
    infer."""

def infer(
    data: str,
    shapes: Union[str, Shapes],
    *,
    data_format: Format = "turtle",
    data_base_iri: Optional[str] = None,
    shapes_format: Format = "turtle",
    shapes_base_iri: Optional[str] = None,
    rule_sets: Optional[Sequence[str]] = None,
    subclass_of_in_shapes_graph: bool = False,
    max_depth: int = 256,
    max_rule_iterations: int = 1000,
    max_inferred_triples: int = 1_000_000,
    output_format: Format = "turtle",
) -> dict[str, Any]:
    """Executes the inference rules of a shapes graph on a data graph and
    returns the inferred triples: the triples the rules produce that the
    data graph does not have.

    The result is a dict with `triples`, a list of dicts with `subject`,
    `predicate` and `object` (terms, as in a report), `turtle`, the same
    triples as Turtle, and `output`, the same triples in the syntax of
    `output_format` (Turtle by default). `rule_sets` names the rule sets (sh:RuleSet) to
    execute; without it, all rules of the shapes graph are executed.

    Raises ParseError for invalid input text and ShaclFailure if the rules
    cannot be executed."""

def infer_rules(
    data: str,
    rules: Union[str, RuleSet],
    *,
    data_format: Format = "turtle",
    data_base_iri: Optional[str] = None,
    rules_base_iri: Optional[str] = None,
    max_inferred_triples: int = 1_000_000,
    output_format: Format = "turtle",
) -> dict[str, Any]:
    """Evaluates a SPARQL-RL rule set on a data graph and returns the
    inferred triples: the triples of its DATA blocks and the triples its
    rules produce, without those the data graph has.

    The result is a dict with `triples`, `turtle` and `output`, as `infer`
    returns it; the Turtle uses the prefixes of the rule set. `rules_base_iri`
    resolves relative IRIs in the rules text until it declares a base with
    BASE.

    Raises ParseError for invalid input text and ShaclFailure if the rule
    set cannot be evaluated."""

def check_syntax(
    text: str,
    format: Optional[Format] = None,
    base_iri: Optional[str] = None,
) -> dict[str, int]:
    """Parses a text (Turtle if `format` is None) and returns `{"triples": n}`,
    the number of triples of the graph. Raises ParseError, with `source` None,
    if the text is not valid."""
