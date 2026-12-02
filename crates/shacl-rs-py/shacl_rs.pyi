"""Type stubs for the shacl_rs extension module."""

from typing import Any, Literal, Optional, Sequence, Union

Format = Literal["turtle", "ntriples"]
Severity = Literal["violation", "warning", "info"]

__version__: str

class ShaclFailure(Exception):
    """Validation could not be carried out, so there is no report."""

    kind: str
    """'illFormedShapesGraph', 'unsupportedRecursion', 'resourceLimit',
    'nodeExpression', 'sparql' or 'unsupported'."""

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
    ) -> Report: ...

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
) -> Report:
    """Validates data against shapes. Raises ParseError for invalid input
    text and ShaclFailure if validation cannot be carried out."""
