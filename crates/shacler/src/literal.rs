//! Literal handling: XSD lexical validity, SPARQL ordering, string values and
//! language-range matching.

use std::cmp::Ordering;
use std::str::FromStr;

use oxsdatatypes as xs;

use crate::rdf::{Literal, Term};
use crate::vocab::xsd;

/// Bounds of the integer datatypes derived from `xsd:integer`, as
/// `(datatype, minimum, maximum)`; `None` means unbounded.
const INTEGER_TYPES: [(&str, Option<i128>, Option<i128>); 13] = [
    (xsd::INTEGER, None, None),
    (xsd::LONG, Some(i64::MIN as i128), Some(i64::MAX as i128)),
    (xsd::INT, Some(i32::MIN as i128), Some(i32::MAX as i128)),
    (xsd::SHORT, Some(i16::MIN as i128), Some(i16::MAX as i128)),
    (xsd::BYTE, Some(i8::MIN as i128), Some(i8::MAX as i128)),
    (xsd::NON_NEGATIVE_INTEGER, Some(0), None),
    (xsd::POSITIVE_INTEGER, Some(1), None),
    (xsd::UNSIGNED_LONG, Some(0), Some(u64::MAX as i128)),
    (xsd::UNSIGNED_INT, Some(0), Some(u32::MAX as i128)),
    (xsd::UNSIGNED_SHORT, Some(0), Some(u16::MAX as i128)),
    (xsd::UNSIGNED_BYTE, Some(0), Some(u8::MAX as i128)),
    (xsd::NON_POSITIVE_INTEGER, None, Some(0)),
    (xsd::NEGATIVE_INTEGER, None, Some(-1)),
];

/// An exact decimal number: sign, integer digits and fraction digits, with no
/// leading zeros in the integer part and no trailing zeros in the fraction.
/// Integers of any size fit, so validity and ordering never depend on a
/// machine integer width.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Exact {
    negative: bool,
    int: String,
    frac: String,
}

impl Exact {
    /// Parses `[+-]? digits ( '.' digits* )?` or `[+-]? '.' digits`.
    fn parse(lexical: &str, allow_fraction: bool) -> Option<Self> {
        let (negative, rest) = match lexical.as_bytes().first()? {
            b'-' => (true, &lexical[1..]),
            b'+' => (false, &lexical[1..]),
            _ => (false, lexical),
        };
        let (int, frac) = match rest.split_once('.') {
            Some((int, frac)) if allow_fraction => (int, frac),
            Some(_) => return None,
            None => (rest, ""),
        };
        if int.is_empty() && frac.is_empty() {
            return None;
        }
        if !int.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let int = int.trim_start_matches('0').to_owned();
        let frac = frac.trim_end_matches('0').to_owned();
        let negative = negative && !(int.is_empty() && frac.is_empty());
        Some(Self {
            negative,
            int,
            frac,
        })
    }

    fn cmp_magnitude(&self, other: &Self) -> Ordering {
        self.int
            .len()
            .cmp(&other.int.len())
            .then_with(|| self.int.cmp(&other.int))
            .then_with(|| self.frac.cmp(&other.frac))
    }

    fn to_f64(&self) -> f64 {
        let text = format!(
            "{}{}.{}",
            if self.negative { "-" } else { "" },
            if self.int.is_empty() { "0" } else { &self.int },
            if self.frac.is_empty() {
                "0"
            } else {
                &self.frac
            }
        );
        text.parse().unwrap_or(f64::NAN)
    }

    /// The value as an `i128`, if it is an integer that fits.
    fn to_i128(&self) -> Option<i128> {
        if !self.frac.is_empty() {
            return None;
        }
        let magnitude: i128 = if self.int.is_empty() {
            0
        } else {
            self.int.parse().ok()?
        };
        Some(if self.negative { -magnitude } else { magnitude })
    }
}

impl Ord for Exact {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.negative, other.negative) {
            (false, false) => self.cmp_magnitude(other),
            (true, true) => other.cmp_magnitude(self),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
        }
    }
}

impl PartialOrd for Exact {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Checks an integer lexical form against the bounds of its datatype.
fn integer_in_range(value: &Exact, min: Option<i128>, max: Option<i128>) -> bool {
    match value.to_i128() {
        Some(v) => min.is_none_or(|m| v >= m) && max.is_none_or(|m| v <= m),
        // Too large for i128: fine only on the unbounded side it lies on.
        None => {
            if value.negative {
                min.is_none()
            } else {
                max.is_none()
            }
        }
    }
}

/// Parses an `xsd:float` or `xsd:double` lexical form.
fn parse_float(lexical: &str) -> Option<f64> {
    match lexical {
        "INF" | "+INF" => return Some(f64::INFINITY),
        "-INF" => return Some(f64::NEG_INFINITY),
        "NaN" => return Some(f64::NAN),
        _ => {}
    }
    let (mantissa, exponent) = match lexical.find(['e', 'E']) {
        Some(i) => (&lexical[..i], Some(&lexical[i + 1..])),
        None => (lexical, None),
    };
    Exact::parse(mantissa, true)?;
    if let Some(exponent) = exponent {
        let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    lexical.parse().ok()
}

fn parse_boolean_lexical(lexical: &str) -> Option<bool> {
    match lexical {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// A literal value that SPARQL's ordering operators understand.
#[derive(Debug)]
enum Value {
    Exact(Exact),
    Float(f32),
    Double(f64),
    String(String),
    LangString(String, String),
    Boolean(bool),
    DateTime(xs::DateTime),
    Date(xs::Date),
    Time(xs::Time),
    Duration(xs::Duration),
}

/// The typed value of a literal, or `Err(())` if the literal is ill-typed.
/// `Ok(None)` means the datatype is not one the engine interprets.
fn value_of(literal: &Literal) -> Result<Option<Value>, ()> {
    let lexical = literal.value();
    if let Some(language) = literal.language() {
        let tag = match literal.direction() {
            Some(direction) => format!("{}--{direction}", language.to_ascii_lowercase()),
            None => language.to_ascii_lowercase(),
        };
        return Ok(Some(Value::LangString(tag, lexical.to_owned())));
    }
    let datatype = literal.datatype();
    let datatype = datatype.as_str();
    if let Some((_, min, max)) = INTEGER_TYPES.iter().find(|(iri, _, _)| *iri == datatype) {
        let value = Exact::parse(lexical, false).ok_or(())?;
        return if integer_in_range(&value, *min, *max) {
            Ok(Some(Value::Exact(value)))
        } else {
            Err(())
        };
    }
    fn parsed<T: FromStr>(lexical: &str, wrap: fn(T) -> Value) -> Result<Option<Value>, ()> {
        T::from_str(lexical).map(|v| Some(wrap(v))).map_err(|_| ())
    }
    fn checked<T: FromStr>(lexical: &str) -> Result<Option<Value>, ()> {
        T::from_str(lexical).map(|_| None).map_err(|_| ())
    }
    match datatype {
        xsd::STRING => Ok(Some(Value::String(lexical.to_owned()))),
        xsd::DECIMAL => Exact::parse(lexical, true)
            .map(|v| Some(Value::Exact(v)))
            .ok_or(()),
        xsd::DOUBLE => parse_float(lexical)
            .map(|v| Some(Value::Double(v)))
            .ok_or(()),
        xsd::FLOAT => parse_float(lexical)
            .map(|v| Some(Value::Float(v as f32)))
            .ok_or(()),
        xsd::BOOLEAN => parse_boolean_lexical(lexical)
            .map(|v| Some(Value::Boolean(v)))
            .ok_or(()),
        xsd::DATE_TIME => parsed(lexical, Value::DateTime),
        xsd::DATE_TIME_STAMP => {
            let value = xs::DateTime::from_str(lexical).map_err(|_| ())?;
            if value.timezone_offset().is_some() {
                Ok(Some(Value::DateTime(value)))
            } else {
                Err(())
            }
        }
        xsd::DATE => parsed(lexical, Value::Date),
        xsd::TIME => parsed(lexical, Value::Time),
        xsd::DURATION => parsed(lexical, Value::Duration),
        xsd::YEAR_MONTH_DURATION => {
            parsed::<xs::YearMonthDuration>(lexical, |v| Value::Duration(v.into()))
        }
        xsd::DAY_TIME_DURATION => {
            parsed::<xs::DayTimeDuration>(lexical, |v| Value::Duration(v.into()))
        }
        xsd::G_YEAR => checked::<xs::GYear>(lexical),
        xsd::G_MONTH => checked::<xs::GMonth>(lexical),
        xsd::G_DAY => checked::<xs::GDay>(lexical),
        xsd::G_YEAR_MONTH => checked::<xs::GYearMonth>(lexical),
        xsd::G_MONTH_DAY => checked::<xs::GMonthDay>(lexical),
        _ => Ok(None),
    }
}

/// True if the literal's lexical form is not valid for its datatype.
///
/// Only XSD datatypes the engine interprets are checked; a literal of any
/// other datatype is never reported as ill-typed.
pub fn is_ill_typed(literal: &Literal) -> bool {
    value_of(literal).is_err()
}

/// Compares two terms the way SPARQL's `<` operator does.
///
/// `None` means the terms cannot be compared: one of them is not a literal,
/// is ill-typed, or the two are of kinds that have no common ordering (such
/// as a number and a string, or dateTimes with and without a timezone that
/// lie too close together).
pub fn compare(a: &Term, b: &Term) -> Option<Ordering> {
    let (Term::Literal(a), Term::Literal(b)) = (a, b) else {
        return None;
    };
    let a = value_of(a).ok()??;
    let b = value_of(b).ok()??;
    match (&a, &b) {
        (Value::Exact(x), Value::Exact(y)) => Some(x.cmp(y)),
        (
            Value::Exact(_) | Value::Float(_) | Value::Double(_),
            Value::Exact(_) | Value::Float(_) | Value::Double(_),
        ) => {
            let wide = |v: &Value| match v {
                Value::Exact(e) => e.to_f64(),
                Value::Float(f) => f64::from(*f),
                Value::Double(d) => *d,
                _ => f64::NAN,
            };
            if matches!(a, Value::Double(_)) || matches!(b, Value::Double(_)) {
                wide(&a).partial_cmp(&wide(&b))
            } else {
                // Decimal against float: both are promoted to float.
                (wide(&a) as f32).partial_cmp(&(wide(&b) as f32))
            }
        }
        (Value::String(x), Value::String(y)) => Some(x.cmp(y)),
        (Value::LangString(lx, x), Value::LangString(ly, y)) if lx == ly => Some(x.cmp(y)),
        (Value::Boolean(x), Value::Boolean(y)) => Some(x.cmp(y)),
        (Value::DateTime(x), Value::DateTime(y)) => x.partial_cmp(y),
        (Value::Date(x), Value::Date(y)) => x.partial_cmp(y),
        (Value::Time(x), Value::Time(y)) => x.partial_cmp(y),
        (Value::Duration(x), Value::Duration(y)) => x.partial_cmp(y),
        _ => None,
    }
}

/// The value of SPARQL's `str()` function: the IRI string or the lexical
/// form. Blank nodes and triple terms have none.
pub fn str_value(term: &Term) -> Option<&str> {
    match term {
        Term::NamedNode(n) => Some(n.as_str()),
        Term::Literal(l) => Some(l.value()),
        _ => None,
    }
}

/// The integer value of a literal of `xsd:integer` or a type derived from it.
pub fn integer_value(term: &Term) -> Option<i128> {
    let Term::Literal(literal) = term else {
        return None;
    };
    match value_of(literal) {
        Ok(Some(Value::Exact(value))) => value.to_i128(),
        _ => None,
    }
}

/// The value of an `xsd:boolean` literal.
pub fn boolean_value(term: &Term) -> Option<bool> {
    let Term::Literal(literal) = term else {
        return None;
    };
    if literal.datatype().as_str() != xsd::BOOLEAN {
        return None;
    }
    parse_boolean_lexical(literal.value())
}

/// True if the term is the literal `"true"^^xsd:boolean`.
pub fn is_true(term: &Term) -> bool {
    matches!(term, Term::Literal(l) if l.datatype().as_str() == xsd::BOOLEAN && l.value() == "true")
}

/// True if the term is the literal `"false"^^xsd:boolean`.
pub fn is_false(term: &Term) -> bool {
    matches!(term, Term::Literal(l) if l.datatype().as_str() == xsd::BOOLEAN && l.value() == "false")
}

/// SPARQL's `langMatches`: does a language tag match a basic language range?
pub fn lang_matches(tag: &str, range: &str) -> bool {
    if tag.is_empty() {
        return false;
    }
    if range == "*" {
        return true;
    }
    let tag = tag.to_ascii_lowercase();
    let range = range.to_ascii_lowercase();
    tag == range || (tag.starts_with(&range) && tag.as_bytes().get(range.len()) == Some(&b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdf::named;

    fn typed(lexical: &str, datatype: &str) -> Term {
        Term::Literal(Literal::new_typed_literal(lexical, named(datatype)))
    }

    fn ill(lexical: &str, datatype: &str) -> bool {
        let Term::Literal(l) = typed(lexical, datatype) else {
            unreachable!()
        };
        is_ill_typed(&l)
    }

    #[test]
    fn integer_validity_does_not_depend_on_machine_width() {
        assert!(!ill(
            "123456789012345678901234567890123456789012345",
            xsd::INTEGER
        ));
        assert!(!ill("-0", xsd::NON_NEGATIVE_INTEGER));
        assert!(ill("300", xsd::BYTE));
        assert!(ill("c", xsd::BYTE));
        assert!(!ill("-128", xsd::BYTE));
        assert!(ill("1.0", xsd::INTEGER));
        assert!(ill(" 1", xsd::INTEGER));
        assert!(!ill("18446744073709551615", xsd::UNSIGNED_LONG));
        assert!(ill("18446744073709551616", xsd::UNSIGNED_LONG));
        assert!(ill("0", xsd::POSITIVE_INTEGER));
    }

    #[test]
    fn other_datatypes() {
        assert!(!ill("1.", xsd::DECIMAL));
        assert!(!ill(".5", xsd::DECIMAL));
        assert!(ill("1e3", xsd::DECIMAL));
        assert!(!ill("1e3", xsd::DOUBLE));
        assert!(!ill("-INF", xsd::FLOAT));
        assert!(ill("inf", xsd::DOUBLE));
        assert!(ill("yes", xsd::BOOLEAN));
        assert!(ill("2020-13-01", xsd::DATE));
        assert!(!ill("2020-12-01T10:00:00Z", xsd::DATE_TIME));
        assert!(ill("2020-12-01T10:00:00", xsd::DATE_TIME_STAMP));
        assert!(!ill("anything", "http://example.com/custom"));
    }

    #[test]
    fn ordering_follows_sparql() {
        use Ordering::*;
        let cmp = |a: &Term, b: &Term| compare(a, b);
        assert_eq!(
            cmp(&typed("2", xsd::INTEGER), &typed("10", xsd::INTEGER)),
            Some(Less)
        );
        assert_eq!(
            cmp(&typed("-2", xsd::INTEGER), &typed("-10", xsd::INTEGER)),
            Some(Greater)
        );
        assert_eq!(
            cmp(&typed("1.50", xsd::DECIMAL), &typed("1.5", xsd::DECIMAL)),
            Some(Equal)
        );
        assert_eq!(
            cmp(&typed("1", xsd::INTEGER), &typed("1.5", xsd::DOUBLE)),
            Some(Less)
        );
        assert_eq!(
            cmp(
                &typed("99999999999999999999999999999999999999999", xsd::INTEGER),
                &typed("99999999999999999999999999999999999999998", xsd::INTEGER)
            ),
            Some(Greater)
        );
        assert_eq!(
            cmp(&typed("a", xsd::STRING), &typed("b", xsd::STRING)),
            Some(Less)
        );
        assert_eq!(
            cmp(&typed("1", xsd::INTEGER), &typed("a", xsd::STRING)),
            None
        );
        assert_eq!(
            cmp(&typed("NaN", xsd::DOUBLE), &typed("1", xsd::INTEGER)),
            None
        );
        assert_eq!(
            cmp(&typed("x", xsd::INTEGER), &typed("1", xsd::INTEGER)),
            None
        );
        // A dateTime without a timezone is only comparable with one that has a
        // timezone when they are more than 14 hours apart.
        assert_eq!(
            cmp(
                &typed("2002-10-10T12:00:00-05:00", xsd::DATE_TIME),
                &typed("2002-10-10T12:00:00", xsd::DATE_TIME)
            ),
            None
        );
        assert_eq!(
            cmp(
                &typed("2002-10-10T12:00:00Z", xsd::DATE_TIME),
                &typed("2002-10-12T12:00:00", xsd::DATE_TIME)
            ),
            Some(Less)
        );
    }

    #[test]
    fn language_ranges() {
        assert!(lang_matches("en-GB", "en"));
        assert!(lang_matches("EN", "en"));
        assert!(!lang_matches("eng", "en"));
        assert!(lang_matches("fr", "*"));
        assert!(!lang_matches("", "*"));
    }
}
