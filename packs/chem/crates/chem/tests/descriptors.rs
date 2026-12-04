//! Drug-likeness numbers against reference values from RDKit 2026.09.1 (`MolLogP`, `MolMR`,
//! `CalcTPSA`, `CalcNumLipinskiHBD/HBA`, `CalcNumRotatableBonds` (strict, its default),
//! `CalcNumRings`, `CalcNumAromaticRings`, `CalcFractionCSP3`), computed once offline. No runtime
//! dependency on it.

use bench_chem::descriptors::describe;
use bench_chem::read_smiles;

type Row = (&'static str, &'static str, f64, f64, f64, usize, usize, usize, usize, usize, f64, usize);

const REFERENCE: &[Row] = &[
    ("aspirin", "CC(=O)Oc1ccccc1C(=O)O", 1.3101, 44.7103, 63.6, 1, 4, 2, 1, 1, 0.1111, 13),
    ("caffeine", "Cn1cnc2c1c(=O)n(C)c(=O)n2C", -1.0293, 51.196, 61.82, 0, 6, 0, 2, 2, 0.375, 14),
    ("ibuprofen", "CC(C)Cc1ccc(cc1)C(C)C(=O)O", 3.0732, 61.0348, 37.3, 1, 2, 4, 1, 1, 0.4615, 15),
    ("paracetamol", "CC(=O)Nc1ccc(O)cc1", 1.3506, 42.4105, 49.33, 2, 3, 1, 1, 1, 0.125, 11),
    ("nicotine", "CN1CCCC1c1cccnc1", 1.8483, 48.842, 16.13, 0, 2, 1, 2, 1, 0.5, 12),
    ("morphine", "CN1CCC23c4c5ccc(O)c4OC2C(O)C=CC3C1C5", 1.1981, 77.5766, 52.93, 2, 4, 0, 5, 1, 0.5294, 21),
    ("diazepam", "CN1C(=O)CN=C(c2ccccc2)c2cc(Cl)ccc12", 3.1538, 81.81, 32.67, 0, 3, 1, 3, 2, 0.125, 20),
    ("atorvastatin", "CC(C)c1c(C(=O)Nc2ccccc2)c(-c2ccccc2)c(-c2ccc(F)cc2)n1CCC(O)CC(O)CC(=O)O", 6.3136, 157.2466, 111.79, 4, 7, 12, 4, 4, 0.2727, 41),
    ("penicillin_g", "CC1(C)SC2C(NC(=O)Cc3ccccc3)C(=O)N2C1C(=O)O", 0.8608, 85.8045, 86.71, 2, 6, 4, 3, 1, 0.4375, 23),
    ("metformin", "CN(C)C(=N)NC(=N)N", -1.0342, 36.4635, 88.99, 5, 5, 0, 0, 0, 0.5, 9),
    ("sildenafil", "CCCc1nn(C)c2c1nc([nH]c2=O)-c1cc(ccc1OCC)S(=O)(=O)N1CCN(C)CC1", 1.6109, 125.9855, 113.42, 1, 10, 7, 4, 3, 0.5, 33),
    ("omeprazole", "COc1ccc2[nH]c(nc2c1)S(=O)Cc1ncc(C)c(OC)c1C", 2.8997, 93.0211, 77.1, 1, 6, 5, 3, 3, 0.2941, 24),
    ("fluoxetine", "CNCCC(Oc1ccc(cc1)C(F)(F)F)c1ccccc1", 4.435, 79.7987, 21.26, 1, 2, 6, 2, 2, 0.2941, 22),
    ("warfarin", "CC(=O)CC(c1ccccc1)c1c(O)c2ccccc2oc1=O", 3.6096, 87.7318, 67.51, 1, 4, 4, 3, 3, 0.1579, 23),
    ("testosterone", "CC12CCC3C(CCC4=CC(=O)CCC34C)C1CCC2O", 3.8792, 82.7168, 37.3, 1, 2, 0, 4, 0, 0.8421, 21),
    ("cholesterol", "CC(C)CCCC(C)C1CCC2C1(CCC3C2CC=C4C3(CCC(C4)O)C)C", 7.3887, 119.0528, 20.23, 1, 1, 5, 4, 0, 0.9259, 28),
    ("glucose", "OCC1OC(O)C(O)C(O)C1O", -3.2214, 35.986, 110.38, 5, 6, 1, 1, 0, 1.0, 12),
    ("nitrobenzene", "O=[N+]([O-])c1ccccc1", 1.5948, 33.0964, 43.14, 0, 3, 1, 1, 1, 0.0, 9),
    ("acetonitrile", "CC#N", 0.5299, 11.287, 23.79, 0, 1, 0, 0, 0, 0.5, 3),
    ("pyridine", "c1ccncc1", 1.0816, 24.237, 12.89, 0, 1, 0, 1, 1, 0.0, 6),
    ("pyrrole", "c1cc[nH]c1", 1.0147, 20.7927, 15.79, 1, 1, 0, 1, 1, 0.0, 5),
    ("furan", "c1ccoc1", 1.2796, 18.708, 13.14, 0, 1, 0, 1, 1, 0.0, 5),
    ("thiophene", "c1ccsc1", 1.7481, 24.319, 0.0, 0, 0, 0, 1, 1, 0.0, 5),
    ("indole", "c1ccc2[nH]ccc2c1", 2.1679, 38.2987, 15.79, 1, 1, 0, 2, 2, 0.0, 9),
    ("quinoline", "c1ccc2ncccc2c1", 2.2348, 41.743, 12.89, 0, 1, 0, 2, 2, 0.0, 10),
    ("benzoic_acid", "OC(=O)c1ccccc1", 1.3848, 33.4013, 37.3, 1, 2, 1, 1, 1, 0.0, 9),
    ("acetone", "CC(C)=O", 0.5953, 16.355, 17.07, 0, 1, 0, 0, 0, 0.6667, 4),
    ("ethanol", "CCO", -0.0014, 12.7598, 20.23, 1, 1, 0, 0, 0, 1.0, 3),
    ("dmso", "CS(C)=O", -0.0053, 19.9904, 17.07, 0, 1, 0, 0, 0, 1.0, 4),
    ("urea", "NC(N)=O", -0.9762, 13.7708, 69.11, 4, 3, 0, 0, 0, 0.0, 4),
    ("glycine_zwitterion", "[NH3+]CC(=O)[O-]", -3.0218, 12.7621, 67.77, 3, 3, 1, 0, 0, 0.5, 5),
    ("tetramethylammonium", "C[N+](C)(C)C", 0.3224, 23.9564, 0.0, 0, 1, 0, 0, 0, 1.0, 5),
    ("chloroform", "ClC(Cl)Cl", 1.9864, 21.347, 0.0, 0, 0, 0, 0, 0, 1.0, 4),
    ("bromobenzene", "Brc1ccccc1", 2.4491, 34.142, 0.0, 0, 0, 0, 1, 1, 0.0, 7),
    ("iodobenzene", "Ic1ccccc1", 2.2912, 39.159, 0.0, 0, 0, 0, 1, 1, 0.0, 7),
    ("trifluoroacetic", "OC(=O)C(F)(F)F", 0.6333, 13.6908, 37.3, 1, 2, 0, 0, 0, 0.5, 7),
    ("tbu_benzene", "CC(C)(C)c1ccccc1", 2.9841, 45.142, 0.0, 0, 0, 0, 1, 1, 0.4, 10),
    ("imidazole", "c1cnc[nH]1", 0.4097, 18.5877, 28.68, 1, 2, 0, 1, 1, 0.0, 5),
    ("histamine", "NCCc1cnc[nH]1", -0.0891, 31.3461, 54.7, 3, 3, 2, 1, 1, 0.4, 8),
    ("lidocaine", "CCN(CC)CC(=O)Nc1c(C)cccc1C", 2.5837, 72.3337, 32.34, 1, 3, 5, 1, 1, 0.5, 17),
    ("propranolol", "CC(C)NCC(O)COc1cccc2ccccc12", 2.5775, 78.5885, 41.49, 2, 3, 6, 2, 2, 0.375, 19),
    ("naproxen", "COc1ccc2cc(ccc2c1)C(C)C(=O)O", 3.0365, 66.5508, 46.53, 1, 3, 3, 2, 2, 0.2143, 17),
    ("celecoxib", "Cc1ccc(cc1)-c1cc(nn1-c1ccc(cc1)S(N)(=O)=O)C(F)(F)F", 3.5139, 90.1122, 77.98, 2, 5, 3, 3, 3, 0.1176, 26),
    ("ciprofloxacin", "OC(=O)c1cn(C2CC2)c2cc(N3CCNCC3)c(F)cc2c1=O", 1.5833, 88.479, 74.57, 2, 6, 3, 4, 2, 0.4118, 24),
    ("tamoxifen", "CCC(=C(c1ccccc1)c1ccc(OCCN(C)C)cc1)c1ccccc1", 5.9961, 119.582, 12.47, 0, 2, 8, 3, 3, 0.2308, 28),
    ("oxirane", "C1CO1", 0.0166, 10.819, 12.53, 0, 1, 0, 1, 0, 1.0, 3),
    ("aziridine", "C1CN1", -0.4104, 12.8697, 21.94, 1, 1, 0, 1, 0, 1.0, 3),
    ("phenol", "Oc1ccccc1", 1.3922, 28.1068, 20.23, 1, 1, 0, 1, 1, 0.0, 7),
];

#[test]
fn matches_reference_values() {
    let mut report = Vec::new();
    for &(name, smiles, logp, mr, tpsa, hbd, hba, rot, rings, arom, fsp3, heavy) in REFERENCE {
        let m = read_smiles(smiles).unwrap();
        let d = describe(&m);
        let mut bad = Vec::new();
        if (d.logp - logp).abs() > 0.011 {
            bad.push(format!("logP {:.4} vs {logp}", d.logp));
        }
        if (d.mr - mr).abs() > 0.05 {
            bad.push(format!("MR {:.4} vs {mr}", d.mr));
        }
        if (d.tpsa - tpsa).abs() > 0.011 {
            bad.push(format!("TPSA {:.2} vs {tpsa}", d.tpsa));
        }
        for (what, got, want) in [
            ("HBD", d.hbd, hbd),
            ("HBA", d.hba, hba),
            ("rot", d.rotatable_bonds, rot),
            ("rings", d.rings, rings),
            ("arom", d.aromatic_rings, arom),
            ("heavy", d.heavy_atoms, heavy),
        ] {
            if got != want {
                bad.push(format!("{what} {got} vs {want}"));
            }
        }
        if (d.fraction_csp3 - fsp3).abs() > 0.001 {
            bad.push(format!("Fsp3 {:.4} vs {fsp3}", d.fraction_csp3));
        }
        if !bad.is_empty() {
            report.push(format!("{name}: {}", bad.join(", ")));
        }
    }
    assert!(report.is_empty(), "{} of {} differ:\n{}", report.len(), REFERENCE.len(), report.join("\n"));
}
