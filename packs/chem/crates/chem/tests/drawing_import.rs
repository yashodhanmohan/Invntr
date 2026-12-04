//! Drawings from other editors: small original files with known answers. The large sample set
//! is opt-in (see docs/drawing-import.md).

use bench_chem::{ArrowKind, BondOrder, BondStereo, Composition, Graphic, read_drawing, write_smiles};

/// Two carbons and an oxygen with a hydroxide charge, 30 pt bonds, y down.
const ETHANOLATE: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<CDXML BondLength="30" Name="ethanolate">
<page id="1">
<fragment id="2">
<n id="3" p="100 100"/>
<n id="4" p="126 115"/>
<n id="5" p="152 100" Element="8" Charge="-1" NumHydrogens="0"><t p="149 104"><s font="3" size="10">O</s></t></n>
<b id="6" B="3" E="4"/>
<b id="7" B="4" E="5"/>
</fragment>
</page>
</CDXML>"#;

#[test]
fn xml_atoms_bonds_and_charge() {
    let d = read_drawing(ETHANOLATE.as_bytes()).unwrap();
    assert_eq!(d.title, "ethanolate");
    assert_eq!(d.molecule.atom_count(), 3);
    assert_eq!(d.molecule.bond_count(), 2);
    assert_eq!(Composition::whole(&d.molecule).formula(), "C2H5O-");
    assert_eq!(write_smiles(&d.molecule), "CC[O-]");
}

#[test]
fn xml_scales_to_bond_lengths_and_flips_y() {
    let d = read_drawing(ETHANOLATE.as_bytes()).unwrap();
    let pos: Vec<_> = d.molecule.atoms().map(|(_, a)| a.pos).collect();
    let dx = pos[1][0] - pos[0][0];
    let dy = pos[1][1] - pos[0][1];
    assert!((dx - 26.0 / 30.0).abs() < 1e-9);
    // 15 pt further down the page is 0.5 bond lengths lower in drawing units (y up).
    assert!((dy + 0.5).abs() < 1e-9);
}

/// Wedges name their narrow end by the bond's begin or end atom; orders use the file's names.
const ORDERS: &str = r#"<CDXML BondLength="14.4"><page><fragment>
<n id="1" p="0 0"/><n id="2" p="14.4 0"/><n id="3" p="28.8 0"/><n id="4" p="43.2 0"/><n id="5" p="57.6 0"/>
<b B="1" E="2" Display="WedgeEnd"/>
<b B="2" E="3" Order="2"/>
<b B="3" E="4" Display="WedgedHashBegin"/>
<b B="4" E="5" Order="3"/>
</fragment></page></CDXML>"#;

#[test]
fn xml_bond_orders_and_wedges() {
    let d = read_drawing(ORDERS.as_bytes()).unwrap();
    let m = &d.molecule;
    let bonds: Vec<_> = m.bonds().map(|(_, b)| b.clone()).collect();
    let atoms: Vec<_> = m.atoms().map(|(id, _)| id).collect();
    assert_eq!(bonds[0].stereo, BondStereo::Wedge);
    // Narrow end on the end atom (the second one drawn).
    assert_eq!(bonds[0].a, atoms[1]);
    assert_eq!(bonds[1].order, BondOrder::Double);
    assert_eq!(bonds[2].stereo, BondStereo::Hash);
    assert_eq!(bonds[2].a, atoms[2]);
    assert_eq!(bonds[3].order, BondOrder::Triple);
}

/// A reaction: two fragments, an arrow object, conditions text and a plus symbol.
const REACTION: &str = r#"<CDXML BondLength="20"><page>
<fragment><n id="1" p="0 0"/><n id="2" p="20 0" Element="17"/><b B="1" E="2"/></fragment>
<graphic id="9" GraphicType="Symbol" SymbolType="Plus" BoundingBox="40 0 44 4"/>
<fragment><n id="3" p="60 0" Element="8"/></fragment>
<arrow id="10" ArrowheadHead="Full" Head3D="160 0 0" Tail3D="100 0 0"/>
<graphic id="11" SupersededBy="10" GraphicType="Line" ArrowType="FullHead" BoundingBox="160 0 100 0"/>
<t p="120 -8"><s font="3" size="10">heat, </s><s font="3" size="10" face="1">2 h</s></t>
<fragment><n id="4" p="200 0"/><n id="5" p="220 0" Element="8"/><b B="4" E="5"/></fragment>
</page></CDXML>"#;

#[test]
fn xml_reaction_scheme() {
    let d = read_drawing(REACTION.as_bytes()).unwrap();
    assert_eq!(d.molecule.atom_count(), 5);
    let arrows: Vec<_> = d.scheme.arrows().collect();
    assert_eq!(arrows.len(), 1, "the superseded line is the same arrow");
    let (_, tail, head, kind) = arrows[0];
    assert_eq!(kind, ArrowKind::Forward);
    assert!(head[0] > tail[0]);
    let texts: Vec<_> = d.scheme.iter().filter_map(|(_, g)| if let Graphic::Text { text, .. } = g { Some(text.clone()) } else { None }).collect();
    assert_eq!(texts, vec!["heat, 2 h".to_string()]);
    assert_eq!(d.scheme.iter().filter(|(_, g)| matches!(g, Graphic::Plus { .. })).count(), 1);
}

/// A nickname node carries its own expansion with an external connection point.
const NICKNAME: &str = r#"<CDXML BondLength="10"><page><fragment>
<n id="1" p="0 0" Element="8"/>
<n id="2" p="10 0" NodeType="Nickname">
  <fragment>
    <n id="20" p="500 500" NodeType="ExternalConnectionPoint"/>
    <n id="21" p="510 500"/>
    <n id="22" p="520 500"/>
    <b B="20" E="21"/><b B="21" E="22"/>
  </fragment>
  <t><s>Et</s></t>
</n>
<b B="1" E="2"/>
</fragment></page></CDXML>"#;

#[test]
fn xml_nickname_expands_to_atoms() {
    let d = read_drawing(NICKNAME.as_bytes()).unwrap();
    assert_eq!(Composition::whole(&d.molecule).formula(), "C2H6O");
    assert_eq!(d.molecule.atom_count(), 3);
    // The expansion sits where the label was, not where the file kept it.
    let (lo, hi) = d.molecule.bounds().unwrap();
    assert!(hi[0] - lo[0] < 5.0 && hi[1] - lo[1] < 5.0);
}

#[test]
fn unknown_labels_become_text_and_a_warning() {
    let xml = r#"<CDXML BondLength="10"><page><fragment>
<n id="1" p="0 0"/><n id="2" p="10 0" NodeType="GenericNickname" GenericNickname="R"><t><s>R</s></t></n>
<b B="1" E="2"/></fragment></page></CDXML>"#;
    let d = read_drawing(xml.as_bytes()).unwrap();
    assert_eq!(d.molecule.atom_count(), 1);
    assert!(!d.warnings.is_empty());
    assert!(d.scheme.iter().any(|(_, g)| matches!(g, Graphic::Text { text, .. } if text == "R")));
}

#[test]
fn not_a_drawing_is_an_error_not_a_panic() {
    assert!(read_drawing(b"").is_err());
    assert!(read_drawing(b"hello").is_err());
    assert!(read_drawing(b"<CDXML><page><fragment><n").is_err());
    assert!(read_drawing(b"<svg/>").is_err());
}

/// The opt-in sample set: every file under `POTIONCRAFT_DRAWING_DATA` reads without a panic, and
/// with `POTIONCRAFT_DRAWING_DUMP=<file>` what was read is written out for comparison.
#[test]
fn sample_drawings() {
    let Ok(dir) = std::env::var("POTIONCRAFT_DRAWING_DATA") else { return };
    let mut files = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(dir)];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut dump = serde_json::Map::new();
    let (mut ok, mut err) = (0, 0);
    for f in &files {
        let bytes = std::fs::read(f).unwrap();
        if !bench_chem::is_drawing(&bytes) {
            continue;
        }
        let rec = match read_drawing(&bytes) {
            Ok(d) => {
                ok += 1;
                let frags: Vec<_> = d
                    .molecule
                    .components()
                    .iter()
                    .map(|c| {
                        let sub = d.molecule.subset(c);
                        serde_json::json!({"atoms": sub.atom_count(), "bonds": sub.bond_count(), "smiles": write_smiles(&sub), "formula": Composition::whole(&sub).formula()})
                    })
                    .collect();
                serde_json::json!({"frags": frags, "warnings": d.warnings, "arrows": d.scheme.arrows().count(), "graphics": d.scheme.iter().count()})
            }
            Err(e) => {
                err += 1;
                serde_json::json!({"error": e.to_string()})
            }
        };
        dump.insert(f.display().to_string(), rec);
    }
    eprintln!("sample drawings: {ok} read, {err} refused");
    if let Ok(out) = std::env::var("POTIONCRAFT_DRAWING_DUMP") {
        std::fs::write(out, serde_json::to_string_pretty(&dump).unwrap()).unwrap();
    }
}

#[test]
fn stated_hydrogens_hold_unless_stale() {
    // Pyrrole's nitrogen states its hydrogen: aromatic bonds alone cannot tell.
    let pyrrole = r#"<CDXML BondLength="10"><page><fragment>
<n id="1" p="0 0" Element="7" NumHydrogens="1"/><n id="2" p="10 0"/><n id="3" p="13 10"/><n id="4" p="5 16"/><n id="5" p="-3 10"/>
<b B="1" E="2" Order="1.5"/><b B="2" E="3" Order="1.5"/><b B="3" E="4" Order="1.5"/><b B="4" E="5" Order="1.5"/><b B="5" E="1" Order="1.5"/>
</fragment></page></CDXML>"#;
    let d = read_drawing(pyrrole.as_bytes()).unwrap();
    assert_eq!(Composition::whole(&d.molecule).formula(), "C4H5N");
    // A count marked as needing a clean-up is stale; so is one for an atom that lost a bond to a
    // label the app cannot draw.
    let stale = r#"<CDXML BondLength="10"><page><fragment>
<n id="1" p="0 0"/><n id="2" p="10 0" Element="7" NumHydrogens="0" NeedsClean="yes"/><n id="3" p="20 0"/>
<n id="4" p="30 0" Element="8" NumHydrogens="0"/><n id="5" p="40 0" NodeType="GenericNickname"><t><s>R</s></t></n>
<b B="1" E="2"/><b B="2" E="3"/><b B="3" E="4"/><b B="4" E="5"/>
</fragment></page></CDXML>"#;
    let d = read_drawing(stale.as_bytes()).unwrap();
    assert_eq!(write_smiles(&d.molecule), "CNCO");
}

/// Some files state a centre's configuration only as an R/S label, with no wedge drawn: a wedge
/// is added that gives the same label.
#[test]
fn cip_labels_without_wedges_get_a_wedge() {
    for (label, want) in [("R", bench_chem::Cip::R), ("S", bench_chem::Cip::S)] {
        let xml = format!(
            r#"<CDXML BondLength="10"><page><fragment>
<n id="1" p="0 0"/><n id="2" p="9 5" AS="{label}"/><n id="3" p="18 0"/><n id="4" p="27 5"/><n id="5" p="9 15" Element="8"/>
<b B="1" E="2"/><b B="2" E="3"/><b B="3" E="4"/><b B="2" E="5"/>
</fragment></page></CDXML>"#
        );
        let d = read_drawing(xml.as_bytes()).unwrap();
        let st = bench_chem::perceive_stereo(&d.molecule);
        assert_eq!(st.centers.values().copied().collect::<Vec<_>>(), vec![want], "label {label}");
    }
}

/// A wedge drawn from a methyl back to the centre means the same as a hash from the centre.
#[test]
fn backwards_wedge_marks_the_centre() {
    let drawn = |display: &str, b: u32, e: u32| {
        format!(
            r#"<CDXML BondLength="10"><page><fragment>
<n id="1" p="0 0"/><n id="2" p="9 5"/><n id="3" p="18 0"/><n id="4" p="27 5"/><n id="5" p="9 15" Element="8"/>
<b B="1" E="2"/><b B="2" E="3"/><b B="3" E="4"/><b B="{b}" E="{e}" Display="{display}"/>
</fragment></page></CDXML>"#
        )
    };
    let centre = |xml: String| bench_chem::perceive_stereo(&read_drawing(xml.as_bytes()).unwrap().molecule).centers.values().copied().collect::<Vec<_>>();
    let forward = centre(drawn("WedgedHashBegin", 2, 5));
    assert_eq!(forward.len(), 1);
    assert_eq!(centre(drawn("WedgeBegin", 5, 2)), forward);
}

/// An unlabelled carbon always takes its hydrogens from valence; a stated count matters only on a
/// labelled atom.
#[test]
fn unlabelled_carbon_ignores_stated_hydrogens() {
    let xml = r#"<CDXML BondLength="10"><page><fragment>
<n id="1" p="0 0"/><n id="2" p="10 0" NumHydrogens="0"/><n id="3" p="20 0"/>
<n id="4" p="30 0" NumHydrogens="1"><t><s>CH</s></t></n><n id="5" p="40 0"/>
<b B="1" E="2"/><b B="2" E="3"/><b B="3" E="4"/><b B="4" E="5"/>
</fragment></page></CDXML>"#;
    let d = read_drawing(xml.as_bytes()).unwrap();
    assert_eq!(write_smiles(&d.molecule), "C[CH]CCC");
}

/// Builds the binary format by hand: objects are (tag, id, contents, 0), properties (tag, len, data).
struct Bin(Vec<u8>);

impl Bin {
    fn new() -> Bin {
        let mut b = b"VjCD0100".to_vec();
        b.extend([4, 3, 2, 1]);
        b.extend([0; 10]);
        Bin(b)
    }
    fn open(&mut self, tag: u16, id: u32) -> &mut Bin {
        self.0.extend(tag.to_le_bytes());
        self.0.extend(id.to_le_bytes());
        self
    }
    fn close(&mut self) -> &mut Bin {
        self.0.extend([0, 0]);
        self
    }
    fn prop(&mut self, tag: u16, data: &[u8]) -> &mut Bin {
        self.0.extend(tag.to_le_bytes());
        self.0.extend((data.len() as u16).to_le_bytes());
        self.0.extend(data);
        self
    }
    /// A point in points; stored y first, in 1/65536 point.
    fn pos(&mut self, x: f64, y: f64) -> &mut Bin {
        let c = |v: f64| ((v * 65536.0) as i32).to_le_bytes();
        let mut d = c(y).to_vec();
        d.extend(c(x));
        self.prop(0x0200, &d)
    }
}

/// Acetate in the binary format: three nodes, one charged, a double bond, a document name.
fn acetate_binary() -> Vec<u8> {
    let mut b = Bin::new();
    b.open(0x8000, 1).prop(0x0008, b"\0\0acetate").prop(0x0805, &(30i32 * 65536).to_le_bytes());
    b.open(0x8001, 2).open(0x8003, 3);
    b.open(0x8004, 10).pos(100.0, 100.0).close();
    b.open(0x8004, 11).pos(126.0, 115.0).close();
    b.open(0x8004, 12).pos(152.0, 100.0).prop(0x0402, &8i16.to_le_bytes()).close();
    b.open(0x8004, 13).pos(126.0, 145.0).prop(0x0402, &8i16.to_le_bytes()).prop(0x0421, &[0xFF]).close();
    b.open(0x8005, 20).prop(0x0604, &10u32.to_le_bytes()).prop(0x0605, &11u32.to_le_bytes()).close();
    b.open(0x8005, 21).prop(0x0604, &11u32.to_le_bytes()).prop(0x0605, &12u32.to_le_bytes()).prop(0x0600, &2u16.to_le_bytes()).close();
    b.open(0x8005, 22).prop(0x0604, &11u32.to_le_bytes()).prop(0x0605, &13u32.to_le_bytes()).close();
    b.close().close().close().close();
    b.0
}

#[test]
fn binary_atoms_bonds_and_positions() {
    let d = read_drawing(&acetate_binary()).unwrap();
    assert_eq!(d.title, "acetate");
    assert_eq!(Composition::whole(&d.molecule).formula(), "C2H3O2-");
    let pos: Vec<_> = d.molecule.atoms().map(|(_, a)| a.pos).collect();
    // y is stored before x: the second atom is 26 pt right and 15 pt down of the first.
    assert!((pos[1][0] - pos[0][0] - 26.0 / 30.0).abs() < 1e-9);
    assert!((pos[1][1] - pos[0][1] + 0.5).abs() < 1e-9);
}

#[test]
fn binary_old_layout_without_document_tag() {
    // Older files zero the document's tag and id and start its properties straight after.
    let mut b = acetate_binary();
    b[22] = 0;
    b[23] = 0;
    b[24..28].copy_from_slice(&[0, 0, 0, 0]);
    assert_eq!(read_drawing(&b).unwrap().molecule.atom_count(), 4);
}

/// The importer's panic hunt: every fixture cut at every length and with bytes flipped reads to
/// a drawing or an error, never a panic.
#[test]
fn damaged_files_never_panic() {
    let mut fixtures: Vec<Vec<u8>> = [ETHANOLATE, ORDERS, REACTION, NICKNAME].iter().map(|s| s.as_bytes().to_vec()).collect();
    fixtures.push(acetate_binary());
    for f in &fixtures {
        for cut in 0..f.len() {
            let _ = read_drawing(&f[..cut]);
        }
        for i in 0..f.len() {
            for flip in [0x01u8, 0x80, 0xFF] {
                let mut g = f.clone();
                g[i] ^= flip;
                let _ = read_drawing(&g);
            }
        }
    }
    // Lengths that claim more than the file holds, and nesting past any sane depth.
    let mut b = Bin::new();
    b.open(0x8000, 1);
    b.0.extend([0x00, 0x02, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F]);
    assert!(read_drawing(&b.0).is_err());
    let mut deep = Bin::new();
    for i in 0..10_000 {
        deep.open(0x8002, i);
    }
    assert!(read_drawing(&deep.0).is_err());
    let nested = format!("<CDXML>{}{}</CDXML>", "<group>".repeat(5000), "</group>".repeat(5000));
    assert!(read_drawing(nested.as_bytes()).is_err());
}

/// A label whose expansion holds R-groups stays one piece of text, not a half-drawn fragment.
#[test]
fn partly_unknown_expansion_stays_text() {
    let xml = r#"<CDXML BondLength="10"><page><fragment>
<n id="1" p="0 0"/>
<n id="2" p="10 0" NodeType="Fragment">
  <fragment>
    <n id="20" p="0 0" NodeType="ExternalConnectionPoint"/>
    <n id="21" p="10 0"/><n id="22" p="20 0" Element="8"/><n id="23" p="30 0" NodeType="GenericNickname" GenericNickname="R"/>
    <b B="20" E="21"/><b B="21" E="22"/><b B="22" E="23"/>
  </fragment>
  <t><s>CH2OR</s></t>
</n>
<b B="1" E="2"/>
</fragment></page></CDXML>"#;
    let d = read_drawing(xml.as_bytes()).unwrap();
    assert_eq!(d.molecule.atom_count(), 1);
    let texts: Vec<_> = d.scheme.iter().filter_map(|(_, g)| if let Graphic::Text { text, .. } = g { Some(text.clone()) } else { None }).collect();
    assert_eq!(texts, vec!["CH2OR".to_string()]);
}

/// An expansion stored in another place and orientation is turned to point away from the rest of
/// the drawing, with no atom on top of another.
#[test]
fn expansions_point_away_from_the_drawing() {
    // Methoxy on the right end of propane; the file keeps the expansion pointing back left.
    let xml = r#"<CDXML BondLength="10"><page><fragment>
<n id="1" p="0 0"/><n id="2" p="8.7 5"/><n id="3" p="17.3 0"/>
<n id="4" p="26 5" NodeType="Nickname">
  <fragment>
    <n id="20" p="300 300" NodeType="ExternalConnectionPoint"/>
    <n id="21" p="291.3 305" Element="8"/><n id="22" p="282.6 300"/>
    <b B="20" E="21"/><b B="21" E="22"/>
  </fragment>
  <t><s>OMe</s></t>
</n>
<b B="1" E="2"/><b B="2" E="3"/><b B="3" E="4"/>
</fragment></page></CDXML>"#;
    let d = read_drawing(xml.as_bytes()).unwrap();
    let pos: Vec<_> = d.molecule.atoms().map(|(_, a)| a.pos).collect();
    for (i, p) in pos.iter().enumerate() {
        for q in &pos[i + 1..] {
            assert!(bench_chem::dist(*p, *q) > 0.7, "atoms overlap: {pos:?}");
        }
    }
    let methyl = pos.last().unwrap();
    assert!(methyl[0] > pos[2][0], "the methyl points away from the chain: {pos:?}");
}

/// An expansion that carries stereochemistry keeps the file's own layout, so wedges keep their
/// meaning.
#[test]
fn expansions_with_wedges_keep_their_layout() {
    let xml = r#"<CDXML BondLength="10"><page><fragment>
<n id="1" p="0 0"/>
<n id="2" p="10 0" NodeType="Nickname">
  <fragment>
    <n id="20" p="0 0" NodeType="ExternalConnectionPoint"/>
    <n id="21" p="10 0"/><n id="22" p="18.7 5"/><n id="23" p="10 -10" Element="8"/><n id="24" p="27.4 0"/>
    <b B="20" E="21"/><b B="21" E="22"/><b B="21" E="23" Display="WedgeBegin"/><b B="22" E="24"/>
  </fragment>
  <t><s>CH(OH)Et</s></t>
</n>
<b B="1" E="2"/>
</fragment></page></CDXML>"#;
    let d = read_drawing(xml.as_bytes()).unwrap();
    let st = bench_chem::perceive_stereo(&d.molecule);
    // (R), as RDKit reads the same file.
    assert_eq!(st.centers.values().copied().collect::<Vec<_>>(), vec![bench_chem::Cip::R]);
}

/// A bare "C" label with no hydrogens is a carbon atom, not methane.
#[test]
fn bare_carbon_label_keeps_no_hydrogens() {
    // Even when the count is marked stale, the label shows what the author meant.
    let xml = r#"<CDXML BondLength="10"><page><fragment><n id="1" p="0 0" NumHydrogens="0" NeedsClean="yes"><t><s>C</s></t></n>
<n id="2" p="30 0" Element="7" NumHydrogens="0" NeedsClean="yes"><t><s>H2N</s></t></n><n id="3" p="40 0"/><b B="2" E="3"/></fragment></page></CDXML>"#;
    let d = read_drawing(xml.as_bytes()).unwrap();
    let parts: Vec<_> = d.molecule.components().iter().map(|c| Composition::of(&d.molecule, c).formula()).collect();
    assert_eq!(parts, vec!["C".to_string(), "CH5N".to_string()]);
}
