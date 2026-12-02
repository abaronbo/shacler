//! Vocabulary constants, as IRI strings.

macro_rules! vocab {
    ($ns:literal; $($name:ident = $local:literal),* $(,)?) => {
        /// The namespace IRI.
        pub const NS: &str = $ns;
        $(
            #[doc = concat!("`", $ns, $local, "`")]
            pub const $name: &str = concat!($ns, $local);
        )*
    };
}

/// The RDF vocabulary.
pub mod rdf {
    vocab!("http://www.w3.org/1999/02/22-rdf-syntax-ns#";
        TYPE = "type", FIRST = "first", REST = "rest", NIL = "nil",
        REIFIES = "reifies", LANG_STRING = "langString", DIR_LANG_STRING = "dirLangString",
        HTML = "HTML",
    );
}

/// The RDFS vocabulary.
pub mod rdfs {
    vocab!("http://www.w3.org/2000/01/rdf-schema#";
        CLASS = "Class", SUB_CLASS_OF = "subClassOf", LABEL = "label",
    );
}

/// The OWL terms the engine looks at.
pub mod owl {
    vocab!("http://www.w3.org/2002/07/owl#";
        IMPORTS = "imports", VERSION_IRI = "versionIRI", ONTOLOGY = "Ontology",
    );
}

/// XML Schema datatypes.
pub mod xsd {
    vocab!("http://www.w3.org/2001/XMLSchema#";
        STRING = "string", BOOLEAN = "boolean", DECIMAL = "decimal", INTEGER = "integer",
        DOUBLE = "double", FLOAT = "float",
        DATE = "date", TIME = "time", DATE_TIME = "dateTime", DATE_TIME_STAMP = "dateTimeStamp",
        G_YEAR = "gYear", G_MONTH = "gMonth", G_DAY = "gDay",
        G_YEAR_MONTH = "gYearMonth", G_MONTH_DAY = "gMonthDay",
        DURATION = "duration", YEAR_MONTH_DURATION = "yearMonthDuration",
        DAY_TIME_DURATION = "dayTimeDuration",
        BYTE = "byte", SHORT = "short", INT = "int", LONG = "long",
        UNSIGNED_BYTE = "unsignedByte", UNSIGNED_SHORT = "unsignedShort",
        UNSIGNED_INT = "unsignedInt", UNSIGNED_LONG = "unsignedLong",
        POSITIVE_INTEGER = "positiveInteger", NON_NEGATIVE_INTEGER = "nonNegativeInteger",
        NEGATIVE_INTEGER = "negativeInteger", NON_POSITIVE_INTEGER = "nonPositiveInteger",
        HEX_BINARY = "hexBinary", BASE64_BINARY = "base64Binary", ANY_URI = "anyURI",
        LANGUAGE = "language", NORMALIZED_STRING = "normalizedString", TOKEN = "token",
        NMTOKEN = "NMTOKEN", NAME = "Name", NCNAME = "NCName",
    );
}

/// The SHACL node expression vocabulary.
pub mod shnex {
    vocab!("http://www.w3.org/ns/shacl-node-expr#";
        VAR = "var", ARG = "arg", NODES = "nodes",
        PATH_VALUES = "pathValues", FOCUS_NODE = "focusNode",
        EXISTS = "exists", IF = "if", THEN = "then", ELSE = "else",
        DISTINCT = "distinct", INTERSECTION = "intersection", CONCAT = "concat",
        REMOVE = "remove", FILTER_SHAPE = "filterShape", LIMIT = "limit", OFFSET = "offset",
        ORDER_BY = "orderBy", DESC = "desc",
        FLAT_MAP = "flatMap", FIND_FIRST = "findFirst", MATCH_ALL = "matchAll",
        COUNT = "count", MIN = "min", MAX = "max", SUM = "sum",
        INSTANCES_OF = "instancesOf", NODES_MATCHING = "nodesMatching",
        CONFORMS_TO_SHAPE = "conformsToShape",
    );
}

/// The namespace of the SPARQL functions that can be used as node expressions.
pub mod sparql {
    vocab!("http://www.w3.org/ns/sparql#";);
}

/// The SHACL UI vocabulary.
pub mod shui {
    vocab!("http://www.w3.org/ns/shacl-ui/";
        PROPERTY_ROLE = "propertyRole", PARENT_GROUP = "parentGroup",
        CONFIGURATION = "Configuration", DEFAULT_ORDER = "defaultOrder",
    );
}

/// The SHACL vocabulary.
pub mod sh {
    vocab!("http://www.w3.org/ns/shacl#";
        // Shapes
        NODE_SHAPE = "NodeShape", PROPERTY_SHAPE = "PropertyShape", SHAPE_CLASS = "ShapeClass",
        PATH = "path", DEACTIVATED = "deactivated", SEVERITY = "severity", MESSAGE = "message",
        CONDITION = "condition", VALUES = "values", DEFAULT_VALUE = "defaultValue",
        // Targets
        TARGET_NODE = "targetNode", TARGET_CLASS = "targetClass",
        TARGET_SUBJECTS_OF = "targetSubjectsOf", TARGET_OBJECTS_OF = "targetObjectsOf",
        TARGET_WHERE = "targetWhere", SHAPE = "shape",
        // Paths
        INVERSE_PATH = "inversePath", ALTERNATIVE_PATH = "alternativePath",
        ZERO_OR_MORE_PATH = "zeroOrMorePath", ONE_OR_MORE_PATH = "oneOrMorePath",
        ZERO_OR_ONE_PATH = "zeroOrOnePath",
        // Parameters
        CLASS = "class", DATATYPE = "datatype", NODE_KIND = "nodeKind",
        MIN_COUNT = "minCount", MAX_COUNT = "maxCount",
        MIN_EXCLUSIVE = "minExclusive", MIN_INCLUSIVE = "minInclusive",
        MAX_EXCLUSIVE = "maxExclusive", MAX_INCLUSIVE = "maxInclusive",
        MIN_LENGTH = "minLength", MAX_LENGTH = "maxLength",
        PATTERN = "pattern", FLAGS = "flags", SINGLE_LINE = "singleLine",
        LANGUAGE_IN = "languageIn", UNIQUE_LANG = "uniqueLang",
        MEMBER_SHAPE = "memberShape", MIN_LIST_LENGTH = "minListLength",
        MAX_LIST_LENGTH = "maxListLength", UNIQUE_MEMBERS = "uniqueMembers",
        EQUALS = "equals", DISJOINT = "disjoint", SUBSET_OF = "subsetOf",
        LESS_THAN = "lessThan", LESS_THAN_OR_EQUALS = "lessThanOrEquals",
        NOT = "not", AND = "and", OR = "or", XONE = "xone",
        NODE = "node", PROPERTY = "property", SOME_VALUE = "someValue",
        QUALIFIED_VALUE_SHAPE = "qualifiedValueShape",
        QUALIFIED_MIN_COUNT = "qualifiedMinCount", QUALIFIED_MAX_COUNT = "qualifiedMaxCount",
        QUALIFIED_VALUE_SHAPES_DISJOINT = "qualifiedValueShapesDisjoint",
        REIFIER_SHAPE = "reifierShape", REIFICATION_REQUIRED = "reificationRequired",
        CLOSED = "closed", IGNORED_PROPERTIES = "ignoredProperties", BY_TYPES = "ByTypes",
        HAS_VALUE = "hasValue", IN = "in", ROOT_CLASS = "rootClass",
        UNIQUE_VALUES_FOR = "uniqueValuesFor",
        // SHACL-SPARQL
        SPARQL = "sparql", SELECT = "select", ASK = "ask", SPARQL_EXPR = "sparqlExpr",
        PREFIXES = "prefixes", DECLARE = "declare", PREFIX = "prefix", NAMESPACE = "namespace",
        SHAPES_GRAPH = "ShapesGraph", DATA_GRAPH = "DataGraph", RULES_GRAPH = "RulesGraph",
        CONSTRAINT_COMPONENT = "ConstraintComponent", PARAMETER = "parameter",
        OPTIONAL = "optional", VALIDATOR = "validator", NODE_VALIDATOR = "nodeValidator",
        PROPERTY_VALIDATOR = "propertyValidator",
        SPARQL_CC = "SPARQLConstraintComponent",
        // Node expressions
        EXPRESSION = "expression", NODE_BY_EXPRESSION = "nodeByExpression",
        EXPRESSION_CC = "ExpressionConstraintComponent",
        NODE_BY_EXPRESSION_CC = "NodeByExpressionConstraintComponent",
        BODY_EXPRESSION = "bodyExpression", KEY_PARAMETER = "keyParameter",
        LIST_PARAMETER_EXPRESSION_FUNCTION = "ListParameterExpressionFunction",
        NAMED_PARAMETER_EXPRESSION_FUNCTION = "NamedParameterExpressionFunction",
        // Inference rules
        RULE = "rule", RULE_CLASS = "Rule", SPARQL_RULE = "SPARQLRule",
        TRIPLE_RULE = "TripleRule", SPARQL_RULE_TEMPLATE = "SPARQLRuleTemplate",
        CONSTRUCT = "construct", SUBJECT = "subject", PREDICATE = "predicate",
        OBJECT = "object", LAYER = "layer", ORDER = "order", RUN_ONCE = "runOnce",
        EXPECTED_PREDICATE = "expectedPredicate", RULE_PROCESSOR = "ruleProcessor",
        RULE_SET = "RuleSet", HAS_RULE = "hasRule", INCLUDES_RULE_SET = "includesRuleSet",
        TEMP_TRIPLE = "tempTriple",
        ENTAILMENT = "entailment", RULES_ENTAILMENT = "RulesEntailment",
        // Presentation
        GROUP = "group", PROPERTY_GROUP = "PropertyGroup",
        // Features that are not implemented, detected so they are not silently ignored
        TARGET = "target",
        // Node kinds
        IRI = "IRI", BLANK_NODE = "BlankNode", LITERAL = "Literal", TRIPLE_TERM = "TripleTerm",
        BLANK_NODE_OR_IRI = "BlankNodeOrIRI", BLANK_NODE_OR_LITERAL = "BlankNodeOrLiteral",
        IRI_OR_LITERAL = "IRIOrLiteral",
        // Severities
        VIOLATION = "Violation", WARNING = "Warning", INFO = "Info",
        DEBUG = "Debug", TRACE = "Trace",
        // Report
        VALIDATION_REPORT = "ValidationReport", VALIDATION_RESULT = "ValidationResult",
        CONFORMS = "conforms", RESULT = "result", CONFORMANCE_DISALLOWS = "conformanceDisallows",
        FOCUS_NODE = "focusNode", RESULT_PATH = "resultPath", VALUE = "value",
        SOURCE_SHAPE = "sourceShape", SOURCE_CONSTRAINT = "sourceConstraint",
        SOURCE_CONSTRAINT_COMPONENT = "sourceConstraintComponent",
        RESULT_SEVERITY = "resultSeverity", RESULT_MESSAGE = "resultMessage", DETAIL = "detail",
        // Constraint components
        CLASS_CC = "ClassConstraintComponent", DATATYPE_CC = "DatatypeConstraintComponent",
        NODE_KIND_CC = "NodeKindConstraintComponent",
        MIN_COUNT_CC = "MinCountConstraintComponent", MAX_COUNT_CC = "MaxCountConstraintComponent",
        MIN_EXCLUSIVE_CC = "MinExclusiveConstraintComponent",
        MIN_INCLUSIVE_CC = "MinInclusiveConstraintComponent",
        MAX_EXCLUSIVE_CC = "MaxExclusiveConstraintComponent",
        MAX_INCLUSIVE_CC = "MaxInclusiveConstraintComponent",
        MIN_LENGTH_CC = "MinLengthConstraintComponent",
        MAX_LENGTH_CC = "MaxLengthConstraintComponent",
        PATTERN_CC = "PatternConstraintComponent",
        SINGLE_LINE_CC = "SingleLineConstraintComponent",
        LANGUAGE_IN_CC = "LanguageInConstraintComponent",
        UNIQUE_LANG_CC = "UniqueLangConstraintComponent",
        MEMBER_SHAPE_CC = "MemberShapeConstraintComponent",
        MIN_LIST_LENGTH_CC = "MinListLengthConstraintComponent",
        MAX_LIST_LENGTH_CC = "MaxListLengthConstraintComponent",
        UNIQUE_MEMBERS_CC = "UniqueMembersConstraintComponent",
        EQUALS_CC = "EqualsConstraintComponent", DISJOINT_CC = "DisjointConstraintComponent",
        SUBSET_OF_CC = "SubsetOfConstraintComponent",
        LESS_THAN_CC = "LessThanConstraintComponent",
        LESS_THAN_OR_EQUALS_CC = "LessThanOrEqualsConstraintComponent",
        NOT_CC = "NotConstraintComponent", AND_CC = "AndConstraintComponent",
        OR_CC = "OrConstraintComponent", XONE_CC = "XoneConstraintComponent",
        NODE_CC = "NodeConstraintComponent", PROPERTY_CC = "PropertyConstraintComponent",
        SOME_VALUE_CC = "SomeValueConstraintComponent",
        QUALIFIED_MIN_COUNT_CC = "QualifiedMinCountConstraintComponent",
        QUALIFIED_MAX_COUNT_CC = "QualifiedMaxCountConstraintComponent",
        REIFIER_SHAPE_CC = "ReifierShapeConstraintComponent",
        CLOSED_CC = "ClosedConstraintComponent", HAS_VALUE_CC = "HasValueConstraintComponent",
        IN_CC = "InConstraintComponent", ROOT_CLASS_CC = "RootClassConstraintComponent",
        UNIQUE_VALUES_FOR_CC = "UniqueValuesForConstraintComponent",
    );
}
