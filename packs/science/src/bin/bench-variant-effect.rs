#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use bench_science::bio::{aa1_to_3, blosum62, clean_seq, grantham_distance, translate_codon};
use serde_json::{Value, json};

fn translate_cds(cds: &str) -> Vec<char> {
    let bytes = cds.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        let codon = std::str::from_utf8(&bytes[i..i + 3]).unwrap();
        let aa = translate_codon(codon);
        out.push(aa);
        if aa == '*' {
            break;
        }
        i += 3;
    }
    out
}

fn main() {
    let req = Request::read();
    let cds = clean_seq(req.str("cds").unwrap_or_else(|| fail("missing required input 'cds'", None)));
    let pos = req
        .inputs
        .get("pos")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| fail("missing required 1-based 'pos'", None)) as usize;
    let ref_allele = clean_seq(
        req.str("ref_allele").unwrap_or_else(|| fail("missing required 'ref_allele'", None)),
    );
    let alt_allele = clean_seq(
        req.str("alt_allele").unwrap_or_else(|| fail("missing required 'alt_allele'", None)),
    );

    if pos == 0 || pos - 1 + ref_allele.len() > cds.len() {
        fail("variant position/ref_allele out of CDS bounds", Some("pos is 1-based within cds"));
    }
    let start = pos - 1;
    let end = start + ref_allele.len();
    if &cds[start..end] != ref_allele {
        fail(
            &format!("CDS at pos {pos} is '{}', not '{ref_allele}'", &cds[start..end]),
            Some("verify 1-based CDS coordinate and reference allele"),
        );
    }

    let mut mut_cds = String::with_capacity(cds.len() + alt_allele.len());
    mut_cds.push_str(&cds[..start]);
    mut_cds.push_str(&alt_allele);
    mut_cds.push_str(&cds[end..]);

    let wt_prot = translate_cds(&cds);
    let mut_prot = translate_cds(&mut_cds);

    let len_diff = alt_allele.len() as isize - ref_allele.len() as isize;
    let mut first_diff = 0;
    while first_diff < wt_prot.len() && first_diff < mut_prot.len() && wt_prot[first_diff] == mut_prot[first_diff] {
        first_diff += 1;
    }

    let (consequence, hgvs_p, b62, grantham) = if len_diff % 3 != 0 {
        let pos_aa = first_diff + 1;
        let wt_a = wt_prot.get(first_diff).copied().unwrap_or('X');
        let mut_a = mut_prot.get(first_diff).copied().unwrap_or('X');
        (
            "frameshift",
            format!("p.{}{pos_aa}{}fs", aa1_to_3(wt_a), aa1_to_3(mut_a)),
            None,
            None,
        )
    } else if len_diff > 0 {
        ("inframe_insertion", format!("p.pos{}_ins", first_diff + 1), None, None)
    } else if len_diff < 0 {
        ("inframe_deletion", format!("p.pos{}_del", first_diff + 1), None, None)
    } else if wt_prot == mut_prot {
        let codon_pos = (pos - 1) / 3;
        let aa = wt_prot.get(codon_pos).copied().unwrap_or('X');
        ("synonymous", format!("p.{}{}=", aa1_to_3(aa), codon_pos + 1), Some(blosum62(aa, aa)), Some(0.0))
    } else {
        let wt_a = wt_prot.get(first_diff).copied().unwrap_or('X');
        let mut_a = mut_prot.get(first_diff).copied().unwrap_or('X');
        let pos_aa = first_diff + 1;
        let cons = if first_diff == 0 && wt_a == 'M' && mut_a != 'M' {
            "start_loss"
        } else if wt_a == '*' && mut_a != '*' {
            "stop_loss"
        } else if mut_a == '*' {
            "nonsense"
        } else {
            "missense"
        };
        (
            cons,
            format!("p.{}{pos_aa}{}", aa1_to_3(wt_a), aa1_to_3(mut_a)),
            if wt_a != '*' && mut_a != '*' { Some(blosum62(wt_a, mut_a)) } else { None },
            grantham_distance(wt_a, mut_a),
        )
    };

    done(json!({
        "consequence": consequence,
        "hgvs_p": hgvs_p,
        "blosum62": b62,
        "grantham_distance": grantham,
        "wt_protein_len": wt_prot.iter().filter(|&&c| c != '*').count(),
        "mut_protein_len": mut_prot.iter().filter(|&&c| c != '*').count(),
    }));
}
