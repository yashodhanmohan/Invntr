//! Invntr instrument: RNA secondary structure prediction (Zuker-Stiegler MFE +
//! McCaskill partition function) using Turner 2004 nearest-neighbor parameters.

mod energy;
mod mfe;
mod params;
mod partition;
mod solver;

use serde_json::{json, Map, Value};
use std::fs;
use std::process;

fn fail(msg: &str, hint: Option<&str>) -> ! {
    let mut obj = Map::new();
    obj.insert("error".into(), json!(msg));
    if let Some(h) = hint {
        obj.insert("hint".into(), json!(h));
    }
    let _ = fs::write(
        "result.json",
        serde_json::to_string_pretty(&Value::Object(obj)).unwrap(),
    );
    process::exit(0);
}

fn main() {
    let raw = match fs::read_to_string("request.json") {
        Ok(s) => s,
        Err(e) => fail(&format!("cannot read request.json: {e}"), None),
    };
    let req: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => fail(&format!("invalid request.json: {e}"), None),
    };
    let Some(inputs) = req["inputs"].as_object() else {
        fail("request.json missing inputs object", None);
    };

    match solver::dispatch(inputs) {
        Ok(values) => {
            let out = json!({ "values": values });
            if let Err(e) = fs::write("result.json", serde_json::to_string_pretty(&out).unwrap()) {
                eprintln!("cannot write result.json: {e}");
                process::exit(1);
            }
        }
        Err(err) => fail(&err.error, err.hint.as_deref()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::energy::{hairpin_energy, loop_energy, structure_free_energy, MIN_HAIRPIN};
    use crate::mfe::fold_mfe;
    use crate::params::{Base, DangleMode, Pair, Params, R_KCAL_MOL_K, T_REF_K};
    use crate::partition::compute_partition;
    use crate::solver::dispatch;

    fn parse_seq(s: &str) -> Vec<Base> {
        s.chars()
            .map(|c| Base::from_char(c).expect("valid RNA base"))
            .collect()
    }

    fn assert_close(label: &str, got: f64, want: f64, tol: f64) {
        assert!(
            (got - want).abs() <= tol,
            "{label}: got {got:.12}, want {want:.12}, diff {:.3e} > {tol:.1e}",
            (got - want).abs()
        );
    }

    /// Enumerate all valid non-crossing secondary structures over `[0, n)` with min hairpin 3.
    fn enumerate_structures(seq: &[Base]) -> Vec<Vec<(usize, usize)>> {
        fn rec(seq: &[Base], i: usize, j: usize) -> Vec<Vec<(usize, usize)>> {
            if i + MIN_HAIRPIN >= j {
                return vec![Vec::new()];
            }
            // Case 1: i is unpaired.
            let mut out = rec(seq, i + 1, j);
            // Case 2: i is paired with k in [i + 4, j].
            for k in (i + MIN_HAIRPIN + 1)..=j {
                if Pair::from_bases(seq[i], seq[k]).is_some() {
                    let inner_list = rec(seq, i + 1, k - 1);
                    let right_list = if k + 1 <= j {
                        rec(seq, k + 1, j)
                    } else {
                        vec![Vec::new()]
                    };
                    for inner in &inner_list {
                        for right in &right_list {
                            let mut st = Vec::with_capacity(1 + inner.len() + right.len());
                            st.push((i, k));
                            st.extend_from_slice(inner);
                            st.extend_from_slice(right);
                            out.push(st);
                        }
                    }
                }
            }
            out
        }
        rec(seq, 0, seq.len() - 1)
    }

    #[test]
    fn nndb_turner_2004_hairpin_examples() {
        let p37 = Params::at_temperature(T_REF_K);
        let p38 = Params::at_temperature(T_REF_K + 1.0);
        // NNDB Section 5.3 Example 1: 6-nt hairpin closed by A-U with A-A first mismatch.
        // dG37 = -2.11 - 2.24 - 2.11 + 0.45 - 0.8 + 5.4 = -1.41 (NNDB prints -1.4)
        // dH   = -10.44 - 11.40 - 10.44 + 3.72 - 3.9 - 2.9 = -35.36 (NNDB prints -35.4)
        let s1 = parse_seq("CACAAAAAAAUGUG");
        let pairs1 = vec![(0, 13), (1, 12), (2, 11), (3, 10)];
        let e1 = structure_free_energy(&s1, &pairs1, &p37, DangleMode::D0);
        assert_close("NNDB Sec 5.3 Ex1 dG37", e1, -1.41, 1e-12);
        let e1_38 = structure_free_energy(&s1, &pairs1, &p38, DangleMode::D0);
        assert_close("NNDB Sec 5.3 Ex1 dH", e1 - T_REF_K * (e1_38 - e1), -35.36, 1e-9);

        // NNDB Section 5.3 Example 2: 5-nt hairpin closed by A-U with G-G first mismatch.
        // dG37 = -2.11 - 2.24 - 2.11 + 0.45 - 0.8 - 0.8 + 5.7 = -1.91 (NNDB prints -1.9)
        // dH   = -10.44 - 11.40 - 10.44 + 3.72 - 3.5 + 3.6 = -28.46 (NNDB prints -28.5)
        let s2 = parse_seq("CACAGAAAGUGUG");
        let pairs2 = vec![(0, 12), (1, 11), (2, 10), (3, 9)];
        let e2 = structure_free_energy(&s2, &pairs2, &p37, DangleMode::D0);
        assert_close("NNDB Sec 5.3 Ex2 dG37", e2, -1.91, 1e-12);
        let e2_38 = structure_free_energy(&s2, &pairs2, &p38, DangleMode::D0);
        assert_close("NNDB Sec 5.3 Ex2 dH", e2 - T_REF_K * (e2_38 - e2), -28.46, 1e-9);

        // Exact NNDB Section 5.3 Example 3: 4-nt special tetraloop CcgagG (stem CG/AU/CG/CG).
        let s3 = parse_seq("CACCCGAGGGUG");
        let pairs3 = vec![(0, 11), (1, 10), (2, 9), (3, 8)];
        // -2.11 - 2.24 - 3.26 + 3.5 (special CcgagG) = -4.11 (NNDB prints -4.1)
        let e3 = structure_free_energy(&s3, &pairs3, &p37, DangleMode::D0);
        assert_close("NNDB Sec 5.3 Ex3 dG37 (CcgagG)", e3, -4.11, 1e-12);

        // Check enthalpy of Example 3 via thermodynamic identity dH = dG(T) - T * d(dG)/dT:
        // Since dG(T) is linear in T, dH = dG(T=0) = dG(310.15) - 310.15 * (dG(311.15) - dG(310.15)).
        let e3_38 = structure_free_energy(&s3, &pairs3, &p38, DangleMode::D0);
        let dh3 = e3 - T_REF_K * (e3_38 - e3);
        // -10.44 - 11.40 - 13.39 - 6.6 = -41.83 (NNDB prints -41.8)
        assert_close("NNDB Sec 5.3 Ex3 dH (CcgagG)", dh3, -41.83, 1e-9);

        // NNDB Section 5.3 Example 4: 6-nt all-C loop.
        // dG37 = -2.11 - 2.24 - 2.11 + 0.45 - 0.7 + 5.4 + 6*0.3 + 1.6 = +2.09 (NNDB prints 2.1)
        // dH   = -10.44 - 11.40 - 10.44 + 3.72 + 6.0 - 2.9 + 6*3.4 + 7.6 = +2.54 (NNDB prints +2.5)
        let s4 = parse_seq("CACACCCCCCUGUG");
        let pairs4 = vec![(0, 13), (1, 12), (2, 11), (3, 10)];
        let e4 = structure_free_energy(&s4, &pairs4, &p37, DangleMode::D0);
        assert_close("NNDB Sec 5.3 Ex4 dG37 (all-C)", e4, 2.09, 1e-12);
        let e4_38 = structure_free_energy(&s4, &pairs4, &p38, DangleMode::D0);
        assert_close("NNDB Sec 5.3 Ex4 dH (all-C)", e4 - T_REF_K * (e4_38 - e4), 2.54, 1e-9);

        // Exact NNDB Section 5.3 Example 5: 5-nt loop with special GGG-U closure and GG mismatch.
        // Helix: CG -> GC -> GC -> GU, 5' strand C-G-G-G, 3' strand U-C-C-G.
        let s5 = parse_seq("CGGGGAAAGUCCG");
        let pairs5 = vec![(0, 12), (1, 11), (2, 10), (3, 9)];
        // -2.36 - 3.26 - 1.53 + 0.45 - 0.8 - 0.8 + 5.7 - 2.2 = -4.80 (NNDB prints -4.8)
        let e5 = structure_free_energy(&s5, &pairs5, &p37, DangleMode::D0);
        assert_close("NNDB Sec 5.3 Ex5 dG37 (GGG-U)", e5, -4.8, 1e-12);
        let e5_38 = structure_free_energy(&s5, &pairs5, &p38, DangleMode::D0);
        let dh5 = e5 - T_REF_K * (e5_38 - e5);
        // -10.64 - 13.39 - 8.33 + 3.72 - 3.5 + 3.6 - 14.8 = -43.34 (NNDB prints -43.3)
        assert_close("NNDB Sec 5.3 Ex5 dH (GGG-U)", dh5, -43.34, 1e-9);
    }

    #[test]
    fn nndb_published_bimolecular_duplex_examples() {
        let p37 = Params::at_temperature(T_REF_K);
        let p38 = Params::at_temperature(T_REF_K + 1.0);
        let enthalpy = |g37: f64, g38: f64| g37 - T_REF_K * (g38 - g37);

        // 1. NNDB Section 7.3 worked example: 2x2 internal loop duplex totaling -1.5 kcal/mol.
        // dG37 = stack(CG->AU) + stack(CG->GC) + intermol_init + 2x2(AU/CG, GA/AG)
        //      = -2.11 - 2.36 + 4.09 - 1.1 = -1.48 kcal/mol (NNDB prints -1.5)
        let si22 = parse_seq("AGACAAAGGAU");
        let g_2x2 = |p: &Params| {
            p.stack[Pair::Cg.idx()][Base::A.idx()][Base::U.idx()]
                + p.stack[Pair::Cg.idx()][Base::G.idx()][Base::C.idx()]
                + p.intermol_init
                + loop_energy(&si22, 0, 10, 3, 7, p)
        };
        let dg_2x2 = g_2x2(&p37);
        assert_close("NNDB Sec 7.3 2x2 duplex dG37", dg_2x2, -1.48, 1e-12);
        // dH = -10.44 - 10.64 + 3.61 - 19.7 = -37.17 (NNDB prints -37.2)
        assert_close("NNDB Sec 7.3 2x2 duplex dH", enthalpy(dg_2x2, g_2x2(&p38)), -37.17, 1e-9);

        // 2. NNDB Section 3.1 worked example: dangling-end duplex totaling -6.6 kcal/mol.
        // Non-self-complementary helix (5'-GCACG-3' / 3'-CGUGC-5') + 3' dangling C on GC (-0.4)
        // + 5' dangling A on CG (-0.2):
        // dG37 = 4.09 - 3.42 - 2.11 - 2.24 - 2.36 - 0.4 - 0.2 = -6.64 kcal/mol (NNDB prints -6.6)
        let g_dang = |p: &Params| {
            p.intermol_init
                + p.stack[Pair::Gc.idx()][Base::C.idx()][Base::G.idx()]
                + p.stack[Pair::Cg.idx()][Base::A.idx()][Base::U.idx()]
                + p.stack[Pair::Au.idx()][Base::C.idx()][Base::G.idx()]
                + p.stack[Pair::Cg.idx()][Base::G.idx()][Base::C.idx()]
                + p.dangle3[Pair::Gc.idx()][Base::C.idx()]
                + p.dangle5[Pair::Cg.idx()][Base::A.idx()]
        };
        let dg_dang = g_dang(&p37);
        assert_close("NNDB Sec 3.1 dangling-end duplex dG37", dg_dang, -6.64, 1e-12);
        // dH = 3.61 - 14.88 - 10.44 - 11.40 - 10.64 - 2.8 - 1.6 = -48.15 (NNDB prints -48.2)
        assert_close("NNDB Sec 3.1 dangling-end duplex dH", enthalpy(dg_dang, g_dang(&p38)), -48.15, 1e-9);

        // 3. NNDB Section 7.3 worked example: 1x5 internal loop duplex totaling +4.7 kcal/mol.
        // dG37 = -2.11 - 2.36 + 4.09 + (2.0 + 0.6*4 + 0 + 0 + 0.7) = +4.72 kcal/mol (NNDB prints +4.7)
        let si15 = parse_seq("AACAAAGAAAAAU");
        let dg_1x5 = p37.stack[Pair::Cg.idx()][Base::A.idx()][Base::U.idx()]
            + p37.stack[Pair::Cg.idx()][Base::G.idx()][Base::C.idx()]
            + p37.intermol_init
            + loop_energy(&si15, 0, 12, 2, 6, &p37);
        assert_close("NNDB Sec 7.3 1x5 duplex dG37", dg_1x5, 4.72, 1e-12);

        // 4. NNDB Section 6.3 worked example: 3-nt bulge duplex totaling +5.4 kcal/mol.
        // dG37 = stack(GC->AU) + intermol_init + AU end + bulge_init(3)
        //      = -2.35 + 4.09 + 0.45 + 3.2 = +5.39 kcal/mol (NNDB prints +5.4)
        let sb3 = parse_seq("AAAAGAAAACU");
        let dg_b3 = p37.stack[Pair::Gc.idx()][Base::A.idx()][Base::U.idx()]
            + p37.intermol_init
            + loop_energy(&sb3, 0, 10, 4, 9, &p37);
        assert_close("NNDB Sec 6.3 3-nt bulge duplex dG37", dg_b3, 5.39, 1e-12);
    }

    #[test]
    fn nndb_turner_2004_bulge_and_internal_examples() {
        let p37 = Params::at_temperature(T_REF_K);

        // Single C bulge adjacent to paired C: outer CG (0,10), bulged C at 1, inner GC (2,9).
        // bulge_init(1) = 3.81, stack(CG->GC) = -2.36, special C bulge = -0.9 -> +0.55
        let sb1 = parse_seq("CCGAAAAGCG");
        let eb1 = loop_energy(&sb1, 0, 9, 2, 8, &p37);
        assert_close("single C bulge adjacent to C", eb1, 3.81 - 2.36 - 0.9, 1e-12);

        // 3-nt bulge closed by AU outer and GC inner:
        // bulge_init(3) = 3.2, AU end = 0.45, CG end = 0.0 -> 3.65
        let sb3 = parse_seq("AAAAGAAAACU");
        let eb3 = loop_energy(&sb3, 0, 10, 4, 9, &p37);
        assert_close("3-nt bulge with AU end", eb3, 3.2 + 0.45, 1e-12);

        // 1x5 internal loop closed by AU outer (0, 12) and CG inner (2, 6):
        // n1 = 1, n2 = 5 -> init(6) = 2.0, asymmetry = 0.6*|1-5| = 2.4,
        // 1x(n-1) mismatches = 0, AU/GU closure (outer AU) = 0.7, inner GC = 0.0 -> total 5.1
        let si15 = parse_seq("AACAAAGAAAAAU");
        let ei15 = loop_energy(&si15, 0, 12, 2, 6, &p37);
        assert_close("NNDB 1x5 internal loop", ei15, 2.0 + 2.4 + 0.7, 1e-12);

        // NNDB 2x2 internal loop example 1: outer AU, inner CG, tandem GA/AG mismatch.
        // Top 5'->3': A G A C ... Bottom 3'<-5': U A G G
        // Sequence: 5'-A G A C AAA G G A U-3' -> (0,10)=AU, (3,7)=CG, X=(G,A), Y=(A,G)
        let si22 = parse_seq("AGACAAAGGAU");
        let ei22 = loop_energy(&si22, 0, 10, 3, 7, &p37);
        assert_close("NNDB 2x2 internal loop dG37", ei22, -1.1, 1e-12);
        let p38 = Params::at_temperature(T_REF_K + 1.0);
        let ei22_38 = loop_energy(&si22, 0, 10, 3, 7, &p38);
        let dh22 = ei22 - T_REF_K * (ei22_38 - ei22);
        assert_close("NNDB 2x2 internal loop dH", dh22, -19.7, 1e-9);

        // 180-degree rotational symmetry of int22 (asymmetric mismatches X=(C,A), Y=(U,G)).
        let si22_a = parse_seq("ACUCAAAGGAU");
        let ei22_a = loop_energy(&si22_a, 0, 10, 3, 7, &p37);
        let si22_a_rot = parse_seq("GGAUAAAACUC");
        let ei22_a_rot = loop_energy(&si22_a_rot, 0, 10, 3, 7, &p37);
        assert_close("int22 asymmetric 180-degree symmetry", ei22_a_rot, ei22_a, 1e-12);

        // 180-degree rotational symmetry of int11 (asymmetric mismatch X=C, Y=G):
        // outer AU (0,8), inner CG (2,6), X=C, Y=G -> 5'-A C C AAA G G U-3'
        // rotated: outer GC (0,8), inner UA (2,6), X'=G, Y'=C -> 5'-G G U AAA A C C-3'
        let si11 = parse_seq("ACCAAAGGU");
        let ei11 = loop_energy(&si11, 0, 8, 2, 6, &p37);
        let si11_rot = parse_seq("GGUAAAACC");
        let ei11_rot = loop_energy(&si11_rot, 0, 8, 2, 6, &p37);
        assert_close("int11 180-degree rotational symmetry", ei11_rot, ei11, 1e-12);

        // 2x3 internal loop (NNDB Sec 7.3 example 3 geometry): outer AU (0, 11) with GG first
        // mismatch (2x3 GG = -0.8), inner CG (3, 7) seen from the loop as G-C (5' purine) with
        // first mismatch 5'G/3'A -> 2x3 5'RG/3'YA = -1.2; init(5) = 2.0; asymmetry 0.6;
        // AU closure 0.7 -> 2.0 + 0.6 - 0.8 - 1.2 + 0.7 = 1.3 (as in the NNDB example).
        let si23_ok = parse_seq("AGACAAAGGGGU");
        let ei23_ok = loop_energy(&si23_ok, 0, 11, 3, 7, &p37);
        assert_close("2x3 internal loop with GA/GG", ei23_ok, 2.0 + 0.6 - 0.8 - 1.2 + 0.7, 1e-12);

        // Published NNDB dangling-end energies at 37 C (from Turner 2004 Section 3 / 9.3):
        // UA + 3'U = -0.1, GC + 3'A = -1.1, GC + 5'C = -0.3, CG + 5'A = -0.2
        assert_close("dangle3(UA, U)", p37.dangle3[Pair::Ua.idx()][Base::U.idx()], -0.1, 1e-12);
        assert_close("dangle3(GC, A)", p37.dangle3[Pair::Gc.idx()][Base::A.idx()], -1.1, 1e-12);
        assert_close("dangle5(GC, C)", p37.dangle5[Pair::Gc.idx()][Base::C.idx()], -0.3, 1e-12);
        assert_close("dangle5(CG, A)", p37.dangle5[Pair::Cg.idx()][Base::A.idx()], -0.2, 1e-12);

        // Verify d2 vs d0 exterior dangle difference on 5'-C GAAAC G A-3' with pair (1, 5) = (G, C):
        // Looking outside (1, 5), pair is (s[5], s[1]) = (C, G); 5' dangle is s[0] = C, 3' dangle is s[6] = A.
        let s_ext = parse_seq("CGAAACA");
        let e_d0 = structure_free_energy(&s_ext, &[(1, 5)], &p37, DangleMode::D0);
        let e_d2 = structure_free_energy(&s_ext, &[(1, 5)], &p37, DangleMode::D2);
        let want_diff = p37.dangle5[Pair::Cg.idx()][Base::C.idx()]
            + p37.dangle3[Pair::Cg.idx()][Base::A.idx()];
        assert_close("d2 vs d0 exterior dangle difference", e_d2 - e_d0, want_diff, 1e-12);

        // Verify 1x2 vs 2x1 180-degree rotational symmetry for identical loop flipped.
        let s12 = parse_seq("CAGAAAACCUG");
        let e12 = loop_energy(&s12, 0, 10, 2, 7, &p37);
        let s21 = parse_seq("CCUGAAAACAG");
        let e21 = loop_energy(&s21, 0, 10, 3, 8, &p37);
        assert_close("int21 180-degree rotational symmetry", e12, e21, 1e-12);

        // All 4 NNDB special hexaloops: tabulated loop value + AU end term of the closing pair
        // (0.45 / 3.72), see NOTES.md for why the end term is added.
        let hex_cases = [
            ("ACAGUGCU", 2.9 + 0.45, -12.8 + 3.72),
            ("ACAGUGAU", 3.6 + 0.45, -11.4 + 3.72),
            ("ACAGUGUU", 1.8 + 0.45, -15.4 + 3.72),
            ("ACAGUACU", 2.8 + 0.45, -16.8 + 3.72),
        ];
        for (hseq, want_dg, want_dh) in hex_cases {
            let s = parse_seq(hseq);
            let dg = hairpin_energy(&s, 0, 7, &p37);
            let dg38 = hairpin_energy(&s, 0, 7, &p38);
            let dh = dg - T_REF_K * (dg38 - dg);
            assert_close(&format!("IRE hexaloop {hseq} dG37"), dg, want_dg, 1e-12);
            assert_close(&format!("IRE hexaloop {hseq} dH"), dh, want_dh, 1e-9);
        }

        // Large hairpin (m = 40 > 9): NNDB extrapolation dG_init(9) + 1.75 RT ln(m/9).
        let mut big = String::from("G");
        big.push_str(&"A".repeat(40));
        big.push('C');
        let sbig = parse_seq(&big);
        let e_big = hairpin_energy(&sbig, 0, 41, &p37);
        // GC end = 0 + init(9) = 6.4 + 1.75 RT ln(40/9) + terminal mismatch(GC, A, A) = -1.1
        let want_big = 6.4 + 1.75 * R_KCAL_MOL_K * T_REF_K * libm::log(40.0_f64 / 9.0) - 1.1;
        assert_close("large hairpin m=40 extrapolation", e_big, want_big, 1e-12);
    }

    #[test]
    fn biological_trna_phe_melting_and_invariants() {
        // Yeast tRNA-Phe (76 nt) classic structural RNA benchmark.
        let trna = "GCGGAUUUAGCUCAGUUGGGAGAGCGCCAGACUGAAGAUCUGGAGGUCCUGUGUUCGAUCCACAGAAUUCGCACCA";
        assert_eq!(trna.len(), 76);
        let seq = parse_seq(trna);

        let mut prev_g_ens = f64::NEG_INFINITY;
        let mut unpaired_37 = 0.0;
        let mut unpaired_hot = 0.0;
        for temp_k in [290.15, 310.15, 355.15] {
            let params = Params::at_temperature(temp_k);
            let mfe = fold_mfe(&seq, &params, DangleMode::D2);
            let rescored = structure_free_energy(&seq, &mfe.pairs, &params, DangleMode::D2);
            assert_close("tRNA MFE rescore", mfe.mfe_kcal_mol, rescored, 1e-10);

            let pf = compute_partition(&seq, &params, DangleMode::D2, mfe.mfe_kcal_mol);
            assert!(pf.ensemble_free_energy_kcal_mol <= mfe.mfe_kcal_mol + 1e-10);
            assert!(pf.mfe_probability > 0.0 && pf.mfe_probability <= 1.0);
            assert!(pf.ensemble_diversity >= 0.0);
            assert!(pf.ensemble_free_energy_kcal_mol > prev_g_ens);
            prev_g_ens = pf.ensemble_free_energy_kcal_mol;
            if (temp_k - 310.15).abs() < 1e-6 {
                unpaired_37 = pf.mean_unpaired_probability;
            }
            if (temp_k - 355.15).abs() < 1e-6 {
                unpaired_hot = pf.mean_unpaired_probability;
            }
        }
        // Melting at 82 C must substantially increase unpaired probability over 37 C.
        assert!(unpaired_hot > unpaired_37 + 0.1);
    }

    #[test]
    fn exact_closed_form_two_state_systems() {
        let p37 = Params::at_temperature(T_REF_K);
        let rt = R_KCAL_MOL_K * T_REF_K;

        // 1. Poly-A: zero canonical pairs possible.
        let poly_a = parse_seq("AAAAAAAAAA");
        let mfe_a = fold_mfe(&poly_a, &p37, DangleMode::D2);
        let pf_a = compute_partition(&poly_a, &p37, DangleMode::D2, mfe_a.mfe_kcal_mol);
        assert_close("poly-A MFE", mfe_a.mfe_kcal_mol, 0.0, 1e-15);
        assert_close("poly-A G_ens", pf_a.ensemble_free_energy_kcal_mol, 0.0, 1e-15);
        assert_close("poly-A p_MFE", pf_a.mfe_probability, 1.0, 1e-15);
        assert_close("poly-A diversity", pf_a.ensemble_diversity, 0.0, 1e-15);

        // 2. Two-state minimal triloop "GAAAC": only 2 valid states ("....." E=0, "(...)" E=5.4).
        let seq = parse_seq("GAAAC");
        let e_hp = hairpin_energy(&seq, 0, 4, &p37);
        assert_close("GAAAC hairpin energy", e_hp, 5.4, 1e-12);
        let mfe = fold_mfe(&seq, &p37, DangleMode::D2);
        let pf = compute_partition(&seq, &p37, DangleMode::D2, mfe.mfe_kcal_mol);
        let q_exact = 1.0 + libm::exp(-5.4 / rt);
        let g_exact = -rt * libm::log(q_exact);
        let p04_exact = libm::exp(-5.4 / rt) / q_exact;
        assert_close("GAAAC MFE", mfe.mfe_kcal_mol, 0.0, 1e-12);
        assert_close("GAAAC G_ens", pf.ensemble_free_energy_kcal_mol, g_exact, 1e-12);
        assert_close("GAAAC p_MFE", pf.mfe_probability, 1.0 / q_exact, 1e-12);
        assert_close("GAAAC P(0,4)", pf.prob_matrix[4], p04_exact, 1e-12);

        // 3. Two-state special triloop "CAACG" (E_hp = 6.8, NNDB special hairpin table).
        let seq_tri = parse_seq("CAACG");
        assert_close("CAACG special triloop", hairpin_energy(&seq_tri, 0, 4, &p37), 6.8, 1e-12);

        // 4. Two-state all-C triloop "GCCCC" (only pair (0,4) allowed since j-i>=4; E_hp = 5.4 + 1.5 = 6.9).
        let seq_c3 = parse_seq("GCCCC");
        assert_close("GCCCC C3 hairpin", hairpin_energy(&seq_c3, 0, 4, &p37), 6.9, 1e-12);
    }

    #[test]
    fn folded_closed_form_nine_state_ensemble() {
        // Non-trivial folded sequence "GCCUCGGC" (d0, 310.15 K): MFE = ((....)) at -0.92 kcal/mol.
        // All 5 allowed canonical pairs (j-i >= 4): (0,4), (0,7), (1,5), (1,6), (2,6).
        // Complete non-crossing ensemble has exactly 9 structures with closed-form Turner 2004 energies:
        //   ........ : 0.0
        //   ((....)) : stack(GC->CG) + special CcucgG = -3.42 + 2.5 = -0.92  (MFE)
        //   (......) : hairpin_init(6) + terminal mismatch(GC,C,G) = 5.4 - 1.1 = +4.3
        //   .(....). : tloop(CCUCGG) = +2.5
        //   (...)... : hairpin_init(3) = +5.4
        //   .(...).. : hairpin_init(3) = +5.4
        //   ..(...). : hairpin_init(3) = +5.4
        //   ((...).) : bulge_init(1) + stack(GC->CG) + hairpin_init(3) = 3.81 - 3.42 + 5.4 = +5.79
        //   (.(...)) : bulge_init(1) + stack(GC->CG) + c_bulge(-0.9) + hairpin_init(3) = +4.89
        let p37 = Params::at_temperature(T_REF_K);
        let rt = R_KCAL_MOL_K * T_REF_K;
        let seq = parse_seq("GCCUCGGC");
        assert_eq!(enumerate_structures(&seq).len(), 9);

        let states: [(f64, &[(usize, usize)]); 9] = [
            (0.0, &[]),
            (-3.42 + 2.5, &[(0, 7), (1, 6)]),
            (4.3, &[(0, 7)]),
            (2.5, &[(1, 6)]),
            (5.4, &[(0, 4)]),
            (5.4, &[(1, 5)]),
            (5.4, &[(2, 6)]),
            (3.81 - 3.42 + 5.4, &[(0, 7), (1, 5)]),
            (3.81 - 3.42 - 0.9 + 5.4, &[(0, 7), (2, 6)]),
        ];
        let mut q = 0.0;
        let mut p_pair = [[0.0_f64; 8]; 8];
        for (e, ps) in states {
            let w = libm::exp(-e / rt);
            q += w;
            for &(i, j) in ps {
                p_pair[i][j] += w;
            }
        }
        for row in &mut p_pair {
            for v in row {
                *v /= q;
            }
        }
        let g_ens = -rt * libm::log(q);
        let p_mfe = libm::exp(-(-3.42 + 2.5) / rt) / q;
        let mut div = 0.0;
        let mut cdist = 0.0;
        let mut unp = [1.0_f64; 8];
        for i in 0..8 {
            for j in (i + 1)..8 {
                let p = p_pair[i][j];
                if p > 0.0 {
                    div += 2.0 * p * (1.0 - p);
                    cdist += if p > 0.5 { 1.0 - p } else { p };
                    unp[i] -= p;
                    unp[j] -= p;
                }
            }
        }
        let mean_unp = unp.iter().sum::<f64>() / 8.0;
        let mea_score = 2.0 * (p_pair[0][7] + p_pair[1][6]) + unp[2] + unp[3] + unp[4] + unp[5];

        let mfe = fold_mfe(&seq, &p37, DangleMode::D0);
        let pf = compute_partition(&seq, &p37, DangleMode::D0, mfe.mfe_kcal_mol);

        assert_eq!(mfe.dot_bracket, "((....))");
        assert_close("GCCUCGGC MFE", mfe.mfe_kcal_mol, -0.92, 1e-12);
        assert_close("GCCUCGGC G_ens", pf.ensemble_free_energy_kcal_mol, g_ens, 1e-12);
        assert_close("GCCUCGGC p_MFE", pf.mfe_probability, p_mfe, 1e-12);
        assert_close("GCCUCGGC diversity", pf.ensemble_diversity, div, 1e-12);
        assert_eq!(pf.centroid_structure, "((....))");
        assert_close("GCCUCGGC centroid_distance", pf.centroid_distance, cdist, 1e-12);
        assert_close("GCCUCGGC centroid_dG", pf.centroid_free_energy_kcal_mol, -0.92, 1e-12);
        assert_eq!(pf.mea_structure, "((....))");
        assert_close("GCCUCGGC mea_score", pf.mea_score, mea_score, 1e-12);
        assert_close("GCCUCGGC mea_dG", pf.mea_free_energy_kcal_mol, -0.92, 1e-12);
        assert_close("GCCUCGGC mean_unpaired", pf.mean_unpaired_probability, mean_unp, 1e-12);
        assert_close("GCCUCGGC P(0,7)", pf.prob_matrix[7], p_pair[0][7], 1e-12);
        assert_close("GCCUCGGC P(1,6)", pf.prob_matrix[8 + 6], p_pair[1][6], 1e-12);
        assert_close("GCCUCGGC P(0,4)", pf.prob_matrix[4], p_pair[0][4], 1e-12);
        assert_close("GCCUCGGC P(1,5)", pf.prob_matrix[8 + 5], p_pair[1][5], 1e-12);
        assert_close("GCCUCGGC P(2,6)", pf.prob_matrix[16 + 6], p_pair[2][6], 1e-12);
    }

    #[test]
    fn brute_force_vs_dp_mfe_and_partition_all_motifs() {
        // Test short sequences covering hairpins, stacks, bulges, internal loops,
        // and genuine 2-branch multibranch loops (len 12-13) across d2/d0 and multiple T!
        let cases = [
            ("GGAAACCC", 310.15, DangleMode::D2),
            ("GGAAACCC", 310.15, DangleMode::D0),
            ("GCCGAAACGGC", 310.15, DangleMode::D2),
            ("GCCGAAACGGC", 285.15, DangleMode::D2),
            ("CGACAAAGUACG", 310.15, DangleMode::D2),
            // 12-nt sequence supporting a 2-branch multibranch loop:
            // ( ( . . . ) ( . . . ) ) -> indices 0-11 enclosing (1,5) and (6,10)
            ("GGAAACGAAACC", 310.15, DangleMode::D2),
            ("GGAAACGAAACC", 310.15, DangleMode::D0),
            ("GGAAACGAAACC", 335.15, DangleMode::D2),
            // 13-nt multibranch with unpaired linker inside multiloop
            ("GGAAACAGAGACC", 310.15, DangleMode::D2),
        ];

        for (seq_str, temp_k, dangle) in cases {
            let seq = parse_seq(seq_str);
            let n = seq.len();
            let params = Params::at_temperature(temp_k);
            let structures = enumerate_structures(&seq);
            assert!(structures.len() >= 2);

            let mut bf_mfe = f64::INFINITY;
            let mut energies = Vec::with_capacity(structures.len());
            for st in &structures {
                let e = structure_free_energy(&seq, st, &params, dangle);
                if e < bf_mfe {
                    bf_mfe = e;
                }
                energies.push(e);
            }

            let mut bf_q_shifted = 0.0;
            let mut bf_pair_w = vec![0.0_f64; n * n];
            for (st, &e) in structures.iter().zip(energies.iter()) {
                let w = libm::exp(-(e - bf_mfe) / params.rt);
                bf_q_shifted += w;
                for &(i, j) in st {
                    bf_pair_w[i * n + j] += w;
                }
            }
            let bf_g_ens = bf_mfe - params.rt * libm::log(bf_q_shifted);
            let bf_p_mfe = 1.0 / bf_q_shifted;

            let mfe = fold_mfe(&seq, &params, dangle);
            let pf = compute_partition(&seq, &params, dangle, mfe.mfe_kcal_mol);

            assert_close(
                &format!("BF vs DP MFE ({seq_str}, {temp_k}, {dangle:?})"),
                mfe.mfe_kcal_mol,
                bf_mfe,
                1e-11,
            );
            assert_close(
                &format!("BF vs DP G_ens ({seq_str}, {temp_k}, {dangle:?})"),
                pf.ensemble_free_energy_kcal_mol,
                bf_g_ens,
                1e-11,
            );
            assert_close(
                &format!("BF vs DP p_MFE ({seq_str}, {temp_k}, {dangle:?})"),
                pf.mfe_probability,
                bf_p_mfe,
                1e-11,
            );

            for i in 0..n {
                for j in (i + 1)..n {
                    let want = bf_pair_w[i * n + j] / bf_q_shifted;
                    let got = pf.prob_matrix[i * n + j];
                    assert_close(
                        &format!("BF vs DP P({i},{j}) ({seq_str}, {temp_k}, {dangle:?})"),
                        got,
                        want,
                        1e-11,
                    );
                }
            }
        }
    }

    #[test]
    fn stress_test_n300_cold_gc_stem_no_overflow() {
        // 300-nt extreme-stability GC stem-loop at 273.15 K (0 C): MFE < -500 kcal/mol!
        let mut s = String::with_capacity(300);
        for _ in 0..74 {
            s.push_str("GC");
        }
        s.push_str("AAAA");
        for _ in 0..74 {
            s.push_str("GC");
        }
        assert_eq!(s.len(), 300);

        let seq = parse_seq(&s);
        let params = Params::at_temperature(273.15);
        let mfe = fold_mfe(&seq, &params, DangleMode::D2);
        let pf = compute_partition(&seq, &params, DangleMode::D2, mfe.mfe_kcal_mol);

        assert!(mfe.mfe_kcal_mol < -400.0);
        assert!(pf.ensemble_free_energy_kcal_mol.is_finite());
        assert!(pf.ensemble_free_energy_kcal_mol <= mfe.mfe_kcal_mol + 1e-9);
        assert!(pf.mfe_probability > 0.0 && pf.mfe_probability <= 1.0);
        assert!(pf.ensemble_diversity.is_finite() && pf.ensemble_diversity >= 0.0);

        // Verify row marginal sums <= 1.0 for every nucleotide.
        let n = seq.len();
        for i in 0..n {
            let mut row_sum = 0.0;
            for j in 0..n {
                if i < j {
                    row_sum += pf.prob_matrix[i * n + j];
                } else if j < i {
                    row_sum += pf.prob_matrix[j * n + i];
                }
            }
            assert!(
                row_sum <= 1.0 + 1e-10,
                "marginal sum at {i} exceeded 1.0: {row_sum}"
            );
        }
    }

    #[test]
    fn dispatch_warnings_and_refusals() {
        // 1. T -> U warning + temperature warning.
        let req = json!({
            "sequence": "gggcgtttcgccc",
            "temperature_k": 298.15
        });
        let val = dispatch(req.as_object().unwrap()).expect("should succeed with warnings");
        assert_eq!(val["sequence"], "GGGCGUUUCGCCC");
        assert_eq!(val["all_ok"], false);
        assert_eq!(val["warnings"].as_array().unwrap().len(), 2);

        // 2. Invalid base refusal.
        let bad = json!({ "sequence": "ACGNUU" });
        let err = dispatch(bad.as_object().unwrap()).unwrap_err();
        assert!(err.error.contains("invalid nucleotide"));

        // 3. Too long refusal.
        let long = json!({ "sequence": "A".repeat(601) });
        let err = dispatch(long.as_object().unwrap()).unwrap_err();
        assert!(err.error.contains("exceeds maximum"));

        // 4. Out-of-range temperature refusal.
        let hot = json!({ "sequence": "GGAAACCC", "temperature_k": 400.0 });
        let err = dispatch(hot.as_object().unwrap()).unwrap_err();
        assert!(err.error.contains("outside supported"));

        // 5. Invalid dangle_mode refusal.
        let bad_d = json!({ "sequence": "GGAAACCC", "dangle_mode": "d1" });
        let err = dispatch(bad_d.as_object().unwrap()).unwrap_err();
        assert!(err.error.contains("unsupported dangle_mode"));
    }

    #[test]
    fn published_nndb_mfe_sequences() {
        let p37 = Params::at_temperature(T_REF_K);
        let cases = [
            // NNDB Sec 5.3 Ex 1: -2.11 - 2.24 - 2.11 + 0.45 - 0.8 + 5.4 = -1.41
            ("CACAAAAAAAUGUG", DangleMode::D0, -1.41, "((((......))))"),
            // NNDB Sec 5.3 Ex 2: -2.11 - 2.24 - 2.11 + 0.45 - 0.8 - 0.8 + 5.7 = -1.91
            ("CACAGAAAGUGUG", DangleMode::D0, -1.91, "((((.....))))"),
            // NNDB Sec 5.3 Ex 3: -2.11 - 2.24 - 3.26 + 3.5 = -4.11
            ("CACCCGAGGGUG", DangleMode::D0, -4.11, "((((....))))"),
            // NNDB Sec 5.3 Ex 5: -2.36 - 3.26 - 1.53 + 0.45 - 0.8 - 0.8 + 5.7 - 2.2 = -4.80
            ("CGGGGAAAGUCCG", DangleMode::D0, -4.8, "((((.....))))"),
            // Hexaloop AcaguguU 1.8 + AU end 0.45 + stacks GC->GC -3.26, GC->AU -2.35 = -3.36
            ("GGACAGUGUUCC", DangleMode::D0, -3.36, "(((......)))"),
            // Ex 3 hairpin -4.11 + 5' dangle C on GC (-0.3) + 3' dangle A on GC (-1.1) = -5.51 in d2
            ("CCACCCGAGGGUGA", DangleMode::D2, -5.51, ".((((....))))."),
            ("CCACCCGAGGGUGA", DangleMode::D0, -4.11, ".((((....))))."),
            // 2x2 AGAC/UAGG (-1.1) + stacks -2.36 - 2.35 + CcgagG 3.5 = -2.31
            ("CGAGACCGAGGGAUCG", DangleMode::D0, -2.31, "(((..(....)..)))"),
            // C bulge (3.81 - 2.36 - 0.9) + stacks -2.35 - 2.24 - 3.42 + CcgagG 3.5 = -3.96
            ("GACCGCCGAGGCGUC", DangleMode::D0, -3.96, "(((.((....)))))"),
            // 1x1 GGC/CGG (-2.3) + stacks -2.24 - 2.36 - 2.36 - 3.42 + AU end 0.45 + CcucgG 2.5 = -9.73
            ("ACGGCGCCUCGGCGGCGU", DangleMode::D0, -9.73, "(((.(((....))).)))"),
            // 1x2 CAG/GAAC (+2.3) + stacks -3.42 - 3.26 - 3.26 - 3.42 + CcucgG 2.5 = -8.56
            ("GCCAGGCCUCGGCCAAGGC", DangleMode::D0, -8.56, "(((.(((....)))..)))"),
            // generic 2x3 (2.0 + 0.6 - 1.1 - 1.1 = +0.4) + stacks -13.36 + CcucgG 2.5 = -10.46
            ("GCCGAGGCCUCGGCCGAAGGC", DangleMode::D0, -10.46, "(((..(((....)))...)))"),
            // generic 3x3 (2.0 - 1.0 - 1.0 = 0.0) + stacks -13.36 + CcucgG 2.5 = -10.86
            ("GCCGAAGGCCUCGGCCGAAGGC", DangleMode::D0, -10.86, "(((...(((....)))...)))"),
            // 3-way multibranch: a + 3c = 9.3 - 2.7 = 6.6; stems -13.63, -10.21 + 2.5, -8.70 + 2.5
            // -> -20.94 (d0); d2 adds six multiloop dangles -5.4 -> -26.34
            (
                "GCGAGCACGGACCUCGGUCCGAGUUGCCUCGGCAACAGCUCGC",
                DangleMode::D0,
                -20.94,
                "((((((.(((((....))))).(((((....))))).))))))",
            ),
            (
                "GCGAGCACGGACCUCGGUCCGAGUUGCCUCGGCAACAGCUCGC",
                DangleMode::D2,
                -26.34,
                "((((((.(((((....))))).(((((....))))).))))))",
            ),
        ];
        for (seq_str, dangle, want_e, want_db) in cases {
            let seq = parse_seq(seq_str);
            let mfe = fold_mfe(&seq, &p37, dangle);
            assert_eq!(mfe.dot_bracket, want_db, "MFE structure for {seq_str} ({dangle:?})");
            assert_close(
                &format!("MFE energy for {seq_str} ({dangle:?})"),
                mfe.mfe_kcal_mol,
                want_e,
                1e-12,
            );
        }

        // NNDB Sec 5.3 Ex 3 at 300.15 K: dG37 = -4.11, dH = -10.44 - 11.40 - 13.39 - 6.6 = -41.83.
        let p300 = Params::at_temperature(300.15);
        let s3 = parse_seq("CACCCGAGGGUG");
        let mfe300 = fold_mfe(&s3, &p300, DangleMode::D0);
        let want300 = -41.83 - (300.15 / T_REF_K) * (-41.83 - (-4.11));
        assert_eq!(mfe300.dot_bracket, "((((....))))");
        assert_close("NNDB Ex3 at 300.15 K", mfe300.mfe_kcal_mol, want300, 1e-12);
    }
}
