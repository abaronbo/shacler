"""Type stubs for the shacl_rs extension module."""

from typing import Any, Literal, Optional, Sequence, Union

Format = Literal["turtle", "ntriples"]
Severity = Literal["violation", "warning", "info"]

__version__: str

class ShaclFailure(Exception):
    """Validation or the execution of rules could not be carried out, so
    there is no result."""

    kind: str
    """'illFormedShapesGraph', 'unsupportedRecursion', 'resourceLimit',
    'nodeExpression', 'sparql', 'rule' or 'unsupported'."""

class ParseError(ValueError):
    """The data or shapes text is not valid."""

    source: Literal["data", "shapes"]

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
    ) -> dict[str, Any]:
        """Executes the inference rules of the shapes graph. See `infer`."""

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
) -> dict[str, Any]:
    """Executes the inference rules of a shapes graph on a data graph and
    returns the inferred triples: the triples the rules produce that the
    data graph does not have.

    The result is a dict with `triples`, a list of dicts with `subject`,
    `predicate` and `object` (terms, as in a report), and `turtle`, the same
    triples as Turtle. `rule_sets` names the rule sets (sh:RuleSet) to
    execute; without it, all rules of the shapes graph are executed.

    Raises ParseError for invalid input text and ShaclFailure if the rules
    cannot be executed."""
