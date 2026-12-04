use crate::Location;

/// A `/key=value` qualifier. `value` is `None` for a qualifier written without `=` (`/pseudo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Qualifier {
    pub key: String,
    pub value: Option<String>,
}

/// An annotated region: a feature key (`CDS`, `promoter`, ...), where it is, and its qualifiers in file order.
///
/// Display colours travel as the ApE qualifiers `ApEinfo_fwdcolor` and `ApEinfo_revcolor`, which
/// are kept and written back like any other qualifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feature {
    pub kind: String,
    pub location: Location,
    pub qualifiers: Vec<Qualifier>,
}

impl Feature {
    /// The name to show: the first non-empty `label`, `gene`, `product` or `note`, else the feature key
    pub fn label(&self) -> String {
        ["label", "gene", "product", "note"].iter().find_map(|k| self.qualifier(k).filter(|v| !v.is_empty())).unwrap_or(&self.kind).to_string()
    }

    /// The value of the first qualifier with this key; `Some("")` for a valueless one (`/pseudo`)
    pub fn qualifier(&self, key: &str) -> Option<&str> {
        self.qualifiers.iter().find(|q| q.key == key).map(|q| q.value.as_deref().unwrap_or(""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LocationOp, Span, Strand};

    fn feature(qualifiers: &[(&str, Option<&str>)]) -> Feature {
        Feature {
            kind: "CDS".into(),
            location: Location {
                spans: vec![Span { start: 0, end: 3, strand: Strand::Forward, partial_start: false, partial_end: false, between: false }],
                op: LocationOp::Single,
                verbatim: None,
            },
            qualifiers: qualifiers.iter().map(|(k, v)| Qualifier { key: (*k).into(), value: v.map(Into::into) }).collect(),
        }
    }

    #[test]
    fn label_prefers_label_then_gene_then_product_then_note() {
        assert_eq!(feature(&[]).label(), "CDS");
        assert_eq!(feature(&[("note", Some("n")), ("product", Some("p"))]).label(), "p");
        assert_eq!(feature(&[("note", Some("n")), ("gene", Some("g")), ("label", Some(""))]).label(), "g");
        assert_eq!(feature(&[("gene", Some("g")), ("label", Some("l"))]).label(), "l");
        assert_eq!(feature(&[("label", None)]).label(), "CDS");
    }

    #[test]
    fn qualifier_lookup() {
        let f = feature(&[("pseudo", None), ("gene", Some("a")), ("gene", Some("b"))]);
        assert_eq!(f.qualifier("pseudo"), Some(""));
        assert_eq!(f.qualifier("gene"), Some("a"));
        assert_eq!(f.qualifier("note"), None);
    }
}
