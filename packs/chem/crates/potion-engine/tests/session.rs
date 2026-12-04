use bench_potion_engine::{Session, command_specs, execute, info, inspect};
use serde_json::{Value as J, json};

fn run(s: &mut Session, id: &str, p: J) -> J {
    execute(s, id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

#[test]
fn draw_ethanol_then_acetic_acid() {
    let mut s = Session::default();
    let r = run(&mut s, "draw.chain", json!({"at": [0, 0], "length": 3}));
    let atoms = r["atoms"].as_array().unwrap().clone();
    assert_eq!(atoms.len(), 3);
    run(&mut s, "atom.setElement", json!({"atom": atoms[2], "element": "O"}));
    assert_eq!(info(s.molecule())["formula"], "C2H6O");
    assert_eq!(info(s.molecule())["smiles"], "CCO");
    // Carbonyl on the middle carbon: bond in the open direction, then make it double.
    let r = run(&mut s, "draw.bond", json!({"from": atoms[1], "element": "O", "order": "double"}));
    assert!(r["bond"].is_u64());
    let i = info(s.molecule());
    assert_eq!(i["formula"], "C2H4O2");
    assert!((i["weight"].as_f64().unwrap() - 60.052).abs() < 0.01);
    assert_eq!(s.history().len(), 3);
}

#[test]
fn undo_redo_and_delete() {
    let mut s = Session::default();
    run(&mut s, "template.add", json!({"name": "benzene", "at": [0, 0]}));
    assert_eq!(info(s.molecule())["formula"], "C6H6");
    run(&mut s, "edit.selectAll", json!({}));
    run(&mut s, "edit.delete", json!({}));
    assert!(s.molecule().is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.molecule().atom_count(), 6);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.molecule().is_empty());
}

#[test]
fn bond_tool_cycles_orders_and_merges_onto_atoms() {
    let mut s = Session::default();
    let r = run(&mut s, "draw.bond", json!({"at": [0, 0], "toAt": [1, 0]}));
    let bond = r["bond"].clone();
    // A second bond ending on top of an existing atom joins it instead of stacking.
    run(&mut s, "draw.bond", json!({"at": [0.5, 0.87], "toAt": [1.05, 0.02]}));
    assert_eq!(s.molecule().atom_count(), 3);
    run(&mut s, "bond.cycleOrder", json!({"bond": bond}));
    run(&mut s, "bond.cycleOrder", json!({"bond": bond}));
    let insp = inspect(&s);
    assert_eq!(insp["bonds"][0]["order"], "triple");
}

#[test]
fn charges_and_counter_ions() {
    let mut s = Session::default();
    let r = run(&mut s, "draw.atom", json!({"at": [0, 0], "element": "N"}));
    run(&mut s, "atom.increaseCharge", json!({"atom": r["atom"]}));
    let r = run(&mut s, "draw.atom", json!({"at": [2, 0], "element": "Cl"}));
    run(&mut s, "atom.setCharge", json!({"atom": r["atom"], "charge": -1}));
    let i = info(s.molecule());
    assert_eq!(i["smiles"], "[Cl-].[NH4+]");
    assert_eq!(i["fragments"].as_array().unwrap().len(), 2);
    assert_eq!(i["formula"], "ClH4N");
}

#[test]
fn save_and_open_round_trip() {
    let dir = std::env::temp_dir().join(format!("potioncraft-engine-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("benzene.potion");
    let mut s = Session::default();
    run(&mut s, "template.add", json!({"name": "benzene", "at": [0, 0]}));
    run(&mut s, "file.save", json!({"path": path}));
    assert!(!s.modified);
    run(&mut s, "file.exportSvg", json!({"path": dir.join("b.svg")}));
    run(&mut s, "file.exportMol", json!({"path": dir.join("b.mol")}));
    let mut t = Session::default();
    run(&mut t, "file.open", json!({"path": path}));
    assert_eq!(info(t.molecule())["smiles"], "c1ccccc1");
    let mut u = Session::default();
    run(&mut u, "file.open", json!({"path": dir.join("b.mol")}));
    assert_eq!(info(u.molecule())["formula"], "C6H6");
    assert!(u.path.is_none(), "a MOL file opens as a new, unsaved drawing");
    std::fs::remove_dir_all(dir).unwrap();
}

/// Every command with hostile parameters: errors are fine, panics are not.
#[test]
fn panic_hunt() {
    let hostile = [
        json!(null),
        json!({}),
        json!([]),
        json!("x"),
        json!({"at": [f64::MAX, -1e308], "toAt": "nope", "from": -1, "to": 4_294_967_296u64}),
        json!({"at": [0], "atom": 99, "bond": 99, "atoms": [99, "x"], "bonds": [-3]}),
        json!({"element": "Zz", "charge": 1000, "count": -1, "mass": 0, "order": 7, "name": "dodecahedrane"}),
        json!({"dx": 1e300, "dy": "NaN", "length": 1_000_000, "rect": [[0], [1, 2, 3]]}),
        json!({"path": "", "text": "garbage\n\n\n999999999"}),
        json!({"path": "/nonexistent/dir/x.potion", "pxPerBond": -5}),
        json!({"atom": 0, "bond": 0, "element": "O", "order": "double", "at": [0, 0], "length": 3, "name": "benzene", "charge": 1}),
    ];
    for spec in command_specs() {
        for p in &hostile {
            // Each on a drawing with something in it, and on an empty one.
            for seeded in [true, false] {
                let mut s = Session::default();
                if seeded {
                    run(&mut s, "template.add", json!({"name": "benzene", "at": [0, 0]}));
                    run(&mut s, "edit.selectAll", json!({}));
                }
                let _ = execute(&mut s, spec.id, p);
                // Whatever happened, the session is still consistent.
                let _ = inspect(&s);
            }
        }
    }
}

#[test]
fn reaction_scheme_workflow() {
    let mut s = Session::default();
    run(&mut s, "draw.reactionSmiles", json!({"text": "CC(=O)O.OCC>[H+]>CC(=O)OCC.O"}));
    let r = run(&mut s, "reaction.info", json!({}));
    assert_eq!(r["reactants"].as_array().unwrap().len(), 2);
    assert_eq!(r["products"].as_array().unwrap().len(), 2);
    assert_eq!(r["reagents"][0]["smiles"], "[H+]");
    assert_eq!(r["balanced"], true);
    // conditions text over the arrow
    let arrow = inspect(&s)["graphics"].as_array().unwrap().iter().find(|g| g["type"] == "arrow").unwrap().clone();
    let mid = [(arrow["tail"][0].as_f64().unwrap() + arrow["head"][0].as_f64().unwrap()) / 2.0, -0.6];
    run(&mut s, "scheme.addText", json!({"at": mid, "text": "reflux"}));
    assert_eq!(run(&mut s, "reaction.info", json!({}))["conditions"], json!(["reflux"]));
    // deleting the water product unbalances it; undo restores
    let water = inspect(&s)["atoms"].as_array().unwrap().iter().rev().find(|a| a["element"] == "O").unwrap()["id"].clone();
    run(&mut s, "edit.delete", json!({"atoms": [water]}));
    assert_eq!(run(&mut s, "reaction.info", json!({}))["balance"], "products have 2 H, 1 O fewer");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "reaction.info", json!({}))["balanced"], true);
    // move everything, scheme included, and export
    run(&mut s, "edit.selectAll", json!({}));
    run(&mut s, "edit.move", json!({"dx": 1.0, "dy": 2.0}));
    let svg = run(&mut s, "mol.svg", json!({}));
    assert!(svg.as_str().unwrap().contains("<polygon"), "arrow head in the SVG");
    // a removed arrow means no reaction
    run(&mut s, "edit.delete", json!({"atoms": [], "bonds": [], "graphics": [arrow["id"]]}));
    assert!(execute(&mut s, "reaction.info", &json!({})).is_err());
}

#[test]
fn nmr_workflow() {
    let mut s = Session::default();
    run(&mut s, "draw.smiles", json!({"text": "CCO"}));
    run(&mut s, "nmr.sample", json!({}));
    let info = run(&mut s, "nmr.info", json!({}));
    assert_eq!(info["nucleus"], "1H");
    assert_eq!(info["integrals"].as_array().unwrap().len(), 3);
    // the OH singlet is the smallest region, so it is the one-proton reference
    assert!(info["report"].as_str().unwrap().contains("2.61 (s, 1H)"), "{}", info["report"]);
    assert!(info["report"].as_str().unwrap().contains("1.22 (t, J = 7.0 Hz, 3H)"), "{}", info["report"]);
    // assign the CH3 region to the methyl carbon
    run(&mut s, "nmr.assign", json!({"index": 2, "atoms": [0]}));
    // manual phase nudge, then back to automatic
    run(&mut s, "nmr.set", json!({"p0": 5.0}));
    assert_eq!(run(&mut s, "nmr.info", json!({}))["settings"]["autoPhase"], false);
    run(&mut s, "nmr.autoPhase", json!({}));
    // reference: move the OH from 2.61 to 2.71
    run(&mut s, "nmr.reference", json!({"observedPpm": 2.61, "targetPpm": 2.71}));
    let info = run(&mut s, "nmr.info", json!({}));
    assert!(info["report"].as_str().unwrap().contains("2.71 (s, 1H)"), "{}", info["report"]);
    // save and reopen: spectrum, regions and assignment survive
    let dir = std::env::temp_dir().join(format!("potioncraft-nmr-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    run(&mut s, "file.save", json!({"path": dir.join("ethanol.potion")}));
    run(&mut s, "nmr.exportJcamp", json!({"path": dir.join("ethanol.jdx")}));
    run(&mut s, "nmr.exportPeaks", json!({"path": dir.join("peaks.csv")}));
    let mut t = Session::default();
    run(&mut t, "file.open", json!({"path": dir.join("ethanol.potion")}));
    let back = run(&mut t, "nmr.info", json!({}));
    assert_eq!(back["integrals"][2]["atoms"], json!([0]));
    assert_eq!(back["report"], info["report"]);
    // the exported processed spectrum opens as a spectrum too
    let mut u = Session::default();
    run(&mut u, "file.open", json!({"path": dir.join("ethanol.jdx")}));
    assert_eq!(run(&mut u, "nmr.info", json!({}))["integrals"].as_array().unwrap().len(), 3);
    std::fs::remove_dir_all(dir).unwrap();
    // undo walks back through spectrum edits
    run(&mut s, "edit.undo", json!({}));
    assert!(run(&mut s, "nmr.info", json!({}))["report"].as_str().unwrap().contains("2.61 (s, 1H)"));
}

#[test]
fn reaction_table_workflow() {
    let mut s = Session::default();
    run(&mut s, "draw.reactionSmiles", json!({"text": "OC(=O)c1ccccc1O.CC(=O)OC(C)=O>OS(=O)(=O)O>CC(=O)Oc1ccccc1C(=O)O.CC(=O)O"}));
    let t = run(&mut s, "reaction.table", json!({}));
    let rows = t["rows"].as_array().unwrap();
    assert_eq!(rows.iter().map(|r| r["role"].as_str().unwrap()).collect::<Vec<_>>(), ["reactant", "reactant", "reagent", "product", "product"]);
    assert_eq!(t["limiting"], J::Null);

    // 1.000 g salicylic acid, 1.5 equiv Ac2O (density 1.08), 1.10 g aspirin isolated
    run(&mut s, "reaction.setAmount", json!({"row": 0, "massMg": 1000}));
    run(&mut s, "reaction.setAmount", json!({"row": 1, "equiv": 1.5, "density": 1.08}));
    let key = rows[3]["key"].as_str().unwrap().to_string();
    let t = run(&mut s, "reaction.setAmount", json!({"row": key, "obtainedMg": 1100}));
    let r = &t["rows"];
    assert_eq!(r[0]["mmol"], 7.24);
    assert_eq!(r[1]["mg"], 1109.0);
    assert_eq!(r[1]["ml"], 1.027);
    assert_eq!(r[3]["theoreticalMg"], 1304.0);
    assert_eq!(r[3]["yield"], 84.3);
    assert_eq!((t["reference"].clone(), t["limiting"].clone()), (json!(0), json!(0)));

    // Survives moving everything, saving and reopening; undo takes back the last entry.
    run(&mut s, "edit.selectAll", json!({}));
    run(&mut s, "edit.move", json!({"dx": 3.0, "dy": -2.0}));
    assert_eq!(run(&mut s, "reaction.table", json!({}))["rows"][3]["yield"], 84.3);
    let path = std::env::temp_dir().join(format!("pc-table-{}.potion", std::process::id()));
    run(&mut s, "file.save", json!({"path": path.to_str().unwrap()}));
    let mut back = Session::default();
    run(&mut back, "file.open", json!({"path": path.to_str().unwrap()}));
    assert_eq!(run(&mut back, "reaction.table", json!({}))["rows"][3]["yield"], 84.3);
    let _ = std::fs::remove_file(&path);
    run(&mut s, "edit.undo", json!({})); // the move
    run(&mut s, "edit.undo", json!({})); // the obtained mass
    assert_eq!(run(&mut s, "reaction.table", json!({}))["rows"][3]["yield"], J::Null);

    // Refusals: two amounts at once, a product amount, a reagent as reference, junk numbers.
    for bad in [
        json!({"row": 0, "massMg": 1, "mmol": 1}),
        json!({"row": 3, "massMg": 5}),
        json!({"row": 2, "reference": true}),
        json!({"row": 0, "massMg": -1}),
        json!({"row": 0, "massMg": 1e300}),
        json!({"row": 99, "massMg": 1}),
        json!({"row": 0, "obtainedMg": 5}),
    ] {
        assert!(execute(&mut s, "reaction.setAmount", &bad).is_err(), "{bad}");
    }
    // null clears
    let t = run(&mut s, "reaction.setAmount", json!({"row": 1, "equiv": null, "density": null}));
    assert_eq!(t["rows"][1]["given"], J::Null);

    let csv = bench_potion_engine::stoich_cmds::table_csv(&s.doc).unwrap();
    assert_eq!(csv.lines().count(), 6);
    assert!(csv.lines().nth(1).unwrap().starts_with("reactant,C7H6O3,"));
}

#[test]
fn drug_likeness() {
    let mut s = Session::default();
    run(&mut s, "draw.smiles", json!({"text": "CC(=O)Oc1ccccc1C(=O)O"}));
    run(&mut s, "draw.smiles", json!({"text": "CC(C)c1c(C(=O)Nc2ccccc2)c(-c2ccccc2)c(-c2ccc(F)cc2)n1CCC(O)CC(O)CC(=O)O"}));
    let r = run(&mut s, "mol.properties", json!({}));
    let f = r["fragments"].as_array().unwrap();
    assert_eq!(f.len(), 2);
    let aspirin = f.iter().find(|x| x["formula"] == "C9H8O4").unwrap();
    assert_eq!(aspirin["logP"], 1.31);
    assert_eq!(aspirin["tpsa"], 63.6);
    assert_eq!((aspirin["hbd"].as_u64(), aspirin["hba"].as_u64(), aspirin["rotatableBonds"].as_u64()), (Some(1), Some(4), Some(2)));
    assert_eq!(aspirin["lipinskiViolations"], 0);
    // atorvastatin breaks two rules (MW > 500, logP > 5)
    let atorva = f.iter().find(|x| x["formula"] == "C33H35FN2O5").unwrap();
    assert_eq!(atorva["lipinskiViolations"], 2);
    assert_eq!(atorva["veber"], false); // 12 rotatable bonds
    // only the fragment holding atom 0
    assert_eq!(run(&mut s, "mol.properties", json!({"atoms": [0]}))["fragments"].as_array().unwrap().len(), 1);
}

#[test]
fn groups_and_templates() {
    let mut s = Session::default();
    run(&mut s, "draw.smiles", json!({"text": "CCNC"}));
    run(&mut s, "group.add", json!({"name": "Boc", "atom": 3}));
    assert_eq!(info(s.molecule())["smiles"], bench_potion_engine::chem::write_smiles(&bench_potion_engine::chem::read_smiles("CCNC(=O)OC(C)(C)C").unwrap()));
    run(&mut s, "group.add", json!({"name": "indole", "atom": 0}));
    assert_eq!(info(s.molecule())["formula"], "C15H20N2O2");
    run(&mut s, "group.add", json!({"name": "ph", "at": [20.0, 0.0]}));
    assert_eq!(info(s.molecule())["fragments"].as_array().unwrap().len(), 2);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(info(s.molecule())["fragments"].as_array().unwrap().len(), 1);
    assert!(execute(&mut s, "group.add", &json!({"name": "unobtainium", "atom": 0})).is_err());
    assert!(execute(&mut s, "group.add", &json!({"name": "Ph"})).is_err());
    let list = run(&mut s, "group.list", json!({}));
    assert!(list.as_array().unwrap().iter().any(|g| g["name"] == "OMe" && g["formula"] == "CH3O"));
}

/// A small reaction drawn in another editor's XML format: chloromethane + hydroxide → methanol.
const OTHER_EDITOR_REACTION: &str = r#"<?xml version="1.0"?>
<CDXML BondLength="20" Name="substitution.xml"><page>
<fragment><n id="1" p="0 0"/><n id="2" p="20 0" Element="17"/><b B="1" E="2"/></fragment>
<fragment><n id="3" p="60 0" Element="8" Charge="-1"/></fragment>
<arrow id="9" ArrowheadHead="Full" Head3D="160 0 0" Tail3D="100 0 0"/>
<fragment><n id="4" p="200 0"/><n id="5" p="220 0" Element="8"/><b B="4" E="5"/></fragment>
<fragment><n id="6" p="200 40" NodeType="GenericNickname"><t><s>R</s></t></n></fragment>
</page></CDXML>"#;

#[test]
fn drawings_from_other_editors_open_by_content() {
    let dir = std::env::temp_dir().join(format!("potioncraft-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The name says nothing: the content decides.
    let path = dir.join("scan-0042");
    std::fs::write(&path, OTHER_EDITOR_REACTION).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "file.open", json!({"path": path}));
    assert_eq!(s.doc.name, "substitution");
    assert_eq!(r["atoms"], 5);
    assert!(r["leftOut"].as_array().is_some_and(|w| !w.is_empty()), "the R label is reported: {r}");
    assert!(s.path.is_none(), "an imported drawing saves as a new .potion");
    assert_eq!(run(&mut s, "reaction.info", json!({}))["reactants"].as_array().unwrap().len(), 2);

    // Import adds the drawing beside what is there, scheme and all, and selects it.
    let mut t = Session::default();
    run(&mut t, "template.add", json!({"name": "benzene", "at": [0, 0]}));
    let r = run(&mut t, "file.importDrawing", json!({"path": path}));
    assert_eq!(r["atoms"].as_array().unwrap().len(), 5);
    assert_eq!(t.selection.atoms.len(), 5);
    assert_eq!(t.molecule().atom_count(), 11);
    let graphics = inspect(&t)["graphics"].as_array().unwrap().clone();
    assert!(graphics.iter().any(|g| g["type"] == "arrow"));
    let arrow_x = graphics.iter().find(|g| g["type"] == "arrow").unwrap()["tail"][0].as_f64().unwrap();
    assert!(arrow_x > 1.5, "the arrow moved with the structures, right of the benzene: {arrow_x}");
    run(&mut t, "edit.undo", json!({}));
    assert_eq!(t.molecule().atom_count(), 6);
    assert!(inspect(&t)["graphics"].as_array().unwrap().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Three records: methanol, ethanol, and one whose connection table is broken.
const LIST_SDF: &str = "methanol\n  test\n\n  2  1  0  0  0  0  0  0  0  0999 V2000\n    0.0000    0.0000    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0\n    1.5000    0.0000    0.0000 O   0  0  0  0  0  0  0  0  0  0  0  0\n  1  2  1  0  0  0  0\nM  END\n> <ID>\nCPD-1\n\n$$$$\nethanol\n  test\n\n  3  2  0  0  0  0  0  0  0  0999 V2000\n    0.0000    0.0000    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0\n    1.5000    0.0000    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0\n    2.2500    1.2990    0.0000 O   0  0  0  0  0  0  0  0  0  0  0  0\n  1  2  1  0  0  0  0\n  2  3  1  0  0  0  0\nM  END\n> <ID>\nCPD-2\n\n$$$$\nbroken\n\n\n 99  0  0  0  0  0  0  0  0  0999 V2000\nM  END\n> <ID>\nCPD-3\n\n$$$$\n";

#[test]
fn structure_lists() {
    let dir = std::env::temp_dir().join(format!("potioncraft-list-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("three.sdf");
    std::fs::write(&path, LIST_SDF).unwrap();
    let formula = |s: &Session| info(s.molecule())["formula"].clone();

    // An SD file with several records opens as a list, its first record drawn.
    let mut s = Session::default();
    run(&mut s, "file.open", json!({"path": path}));
    let page = run(&mut s, "list.info", json!({}));
    assert_eq!(page["count"], 3);
    assert_eq!(page["current"], 0);
    assert_eq!(page["fields"], json!(["ID"]));
    assert_eq!(page["records"][1]["fields"]["ID"], "CPD-2");
    assert_eq!(formula(&s), "CH4O");

    // Select, edit, move on: the edit stays with its record.
    run(&mut s, "list.select", json!({"index": 1}));
    assert_eq!(formula(&s), "C2H6O");
    let oxygen = inspect(&s)["atoms"].as_array().unwrap().iter().find(|a| a["element"] == "O").unwrap()["id"].clone();
    run(&mut s, "atom.setElement", json!({"atom": oxygen, "element": "N"}));
    run(&mut s, "list.select", json!({"index": 0}));
    assert_eq!(formula(&s), "CH4O");
    assert_eq!(run(&mut s, "list.info", json!({}))["records"][1]["edited"], true);

    // Undo goes back to the edited record, drawn as it was left.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "list.info", json!({}))["current"], 1);
    assert_eq!(formula(&s), "C2H7N");
    run(&mut s, "edit.redo", json!({}));

    // A broken record refuses to draw and changes nothing.
    assert!(execute(&mut s, "list.select", &json!({"index": 2})).is_err());
    assert!(execute(&mut s, "list.select", &json!({"index": 99})).is_err());
    assert_eq!(run(&mut s, "list.info", json!({}))["current"], 0);

    // Export writes every record, the edit included, and reopens as the same list.
    let out = dir.join("out.sdf");
    run(&mut s, "file.exportSdf", json!({"path": out}));
    let mut t = Session::default();
    run(&mut t, "file.open", json!({"path": out}));
    assert_eq!(run(&mut t, "list.info", json!({}))["count"], 3);
    run(&mut t, "list.select", json!({"index": 1}));
    assert_eq!(formula(&t), "C2H7N");
    assert_eq!(run(&mut t, "list.info", json!({}))["records"][1]["fields"]["ID"], "CPD-2");

    // One record is a drawing, as before; Open Structure List makes it a list anyway.
    let one = dir.join("one.sdf");
    std::fs::write(&one, LIST_SDF.split("$$$$\n").next().unwrap().to_string() + "$$$$\n").unwrap();
    let mut u = Session::default();
    run(&mut u, "file.open", json!({"path": one}));
    assert!(execute(&mut u, "list.info", &json!({})).is_err());
    run(&mut u, "file.openList", json!({"path": one}));
    assert_eq!(run(&mut u, "list.info", json!({}))["count"], 1);
    run(&mut u, "list.close", json!({}));
    assert!(execute(&mut u, "list.info", &json!({})).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Coefficients typed into the reaction table count in the balance: 3 allyl alcohol + PCl3 ->
/// 3 allyl chloride + H3PO3 is balanced once the 3s are set, without drawing anything three times.
#[test]
fn balance_uses_table_coefficients() {
    let mut s = Session::default();
    run(&mut s, "draw.reactionSmiles", json!({"text": "C=CCO.ClP(Cl)Cl>>C=CCCl.OP(O)O"}));
    assert_eq!(run(&mut s, "reaction.info", json!({}))["balanced"], false);
    let rows = run(&mut s, "reaction.table", json!({}))["rows"].as_array().unwrap().clone();
    for r in &rows {
        if r["smiles"] == "C=CCO" || r["smiles"] == "C=CCCl" {
            run(&mut s, "reaction.setAmount", json!({"row": r["key"], "coefficient": 3}));
        }
    }
    let info = run(&mut s, "reaction.info", json!({}));
    assert_eq!(info["balanced"], true, "{info}");
    assert_eq!(info["balance"], "balanced");
    // A wrong coefficient is described with the right counts.
    let alcohol = rows.iter().find(|r| r["smiles"] == "C=CCO").unwrap()["key"].clone();
    run(&mut s, "reaction.setAmount", json!({"row": alcohol, "coefficient": 2}));
    assert_eq!(run(&mut s, "reaction.info", json!({}))["balance"], "products have 6 H, 3 C, 1 O more");
}
