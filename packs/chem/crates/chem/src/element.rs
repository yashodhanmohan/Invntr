//! The periodic table: symbols, names, standard atomic weights, monoisotopic masses and the
//! normal valences used to count implicit hydrogens.

use serde::{Deserialize, Serialize};

/// An element, by atomic number (1 = H … 118 = Og).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Element(u8);

/// One row of the table.
pub struct ElementData {
    pub symbol: &'static str,
    pub name: &'static str,
    /// Abridged standard atomic weight, g/mol (CIAAW 2024,
    /// https://www.ciaaw.org/abridged-atomic-weights.htm, read 2026-12-11; 84 of 84 equal). For
    /// elements CIAAW gives no weight (no stable isotope), the mass number of a long-lived isotope:
    /// a convention, see [`Element::has_standard_weight`].
    pub weight: f64,
    /// Mass of the most abundant isotope, Da, where tabulated.
    pub monoisotopic: Option<f64>,
}

const fn e(symbol: &'static str, name: &'static str, weight: f64, monoisotopic: Option<f64>) -> ElementData {
    ElementData { symbol, name, weight, monoisotopic }
}

/// Indexed by atomic number − 1.
static TABLE: [ElementData; 118] = [
    e("H", "Hydrogen", 1.008, Some(1.007_825_032)),
    e("He", "Helium", 4.002_6, Some(4.002_603_254)),
    e("Li", "Lithium", 6.94, Some(7.016_003_437)),
    e("Be", "Beryllium", 9.012_2, Some(9.012_183)),
    e("B", "Boron", 10.81, Some(11.009_305)),
    e("C", "Carbon", 12.011, Some(12.0)),
    e("N", "Nitrogen", 14.007, Some(14.003_074_005)),
    e("O", "Oxygen", 15.999, Some(15.994_914_622)),
    e("F", "Fluorine", 18.998, Some(18.998_403_163)),
    e("Ne", "Neon", 20.180, Some(19.992_440_176)),
    e("Na", "Sodium", 22.990, Some(22.989_769_282)),
    e("Mg", "Magnesium", 24.305, Some(23.985_041_697)),
    e("Al", "Aluminium", 26.982, Some(26.981_538_53)),
    e("Si", "Silicon", 28.085, Some(27.976_926_535)),
    e("P", "Phosphorus", 30.974, Some(30.973_761_998)),
    e("S", "Sulfur", 32.06, Some(31.972_071_174)),
    e("Cl", "Chlorine", 35.45, Some(34.968_852_68)),
    e("Ar", "Argon", 39.95, Some(39.962_383_124)),
    e("K", "Potassium", 39.098, Some(38.963_706_486)),
    e("Ca", "Calcium", 40.078, Some(39.962_590_86)),
    e("Sc", "Scandium", 44.956, Some(44.955_908_28)),
    e("Ti", "Titanium", 47.867, Some(47.947_941_98)),
    e("V", "Vanadium", 50.942, Some(50.943_957_04)),
    e("Cr", "Chromium", 51.996, Some(51.940_506_23)),
    e("Mn", "Manganese", 54.938, Some(54.938_043_91)),
    e("Fe", "Iron", 55.845, Some(55.934_936_33)),
    e("Co", "Cobalt", 58.933, Some(58.933_194_29)),
    e("Ni", "Nickel", 58.693, Some(57.935_342_41)),
    e("Cu", "Copper", 63.546, Some(62.929_597_72)),
    e("Zn", "Zinc", 65.38, Some(63.929_142_01)),
    e("Ga", "Gallium", 69.723, Some(68.925_573_5)),
    e("Ge", "Germanium", 72.630, Some(73.921_177_76)),
    e("As", "Arsenic", 74.922, Some(74.921_594_57)),
    e("Se", "Selenium", 78.971, Some(79.916_521_8)),
    e("Br", "Bromine", 79.904, Some(78.918_337_6)),
    e("Kr", "Krypton", 83.798, Some(83.911_497_728)),
    e("Rb", "Rubidium", 85.468, Some(84.911_789_738)),
    e("Sr", "Strontium", 87.62, Some(87.905_612_5)),
    e("Y", "Yttrium", 88.906, Some(88.905_840_3)),
    e("Zr", "Zirconium", 91.222, Some(89.904_697_7)),
    e("Nb", "Niobium", 92.906, Some(92.906_373)),
    e("Mo", "Molybdenum", 95.95, Some(97.905_404_82)),
    e("Tc", "Technetium", 98.0, None),
    e("Ru", "Ruthenium", 101.07, Some(101.904_344_1)),
    e("Rh", "Rhodium", 102.91, Some(102.905_498)),
    e("Pd", "Palladium", 106.42, Some(105.903_480_4)),
    e("Ag", "Silver", 107.87, Some(106.905_091_6)),
    e("Cd", "Cadmium", 112.41, Some(113.903_365_09)),
    e("In", "Indium", 114.82, Some(114.903_878_776)),
    e("Sn", "Tin", 118.71, Some(119.902_201_63)),
    e("Sb", "Antimony", 121.76, Some(120.903_812)),
    e("Te", "Tellurium", 127.60, Some(129.906_222_748)),
    e("I", "Iodine", 126.90, Some(126.904_471_9)),
    e("Xe", "Xenon", 131.29, Some(131.904_155_086)),
    e("Cs", "Caesium", 132.91, Some(132.905_451_961)),
    e("Ba", "Barium", 137.33, Some(137.905_247)),
    e("La", "Lanthanum", 138.91, Some(138.906_356_3)),
    e("Ce", "Cerium", 140.12, None),
    e("Pr", "Praseodymium", 140.91, None),
    e("Nd", "Neodymium", 144.24, None),
    e("Pm", "Promethium", 145.0, None),
    e("Sm", "Samarium", 150.36, None),
    e("Eu", "Europium", 151.96, None),
    e("Gd", "Gadolinium", 157.25, None),
    e("Tb", "Terbium", 158.93, None),
    e("Dy", "Dysprosium", 162.50, None),
    e("Ho", "Holmium", 164.93, None),
    e("Er", "Erbium", 167.26, None),
    e("Tm", "Thulium", 168.93, None),
    e("Yb", "Ytterbium", 173.05, None),
    e("Lu", "Lutetium", 174.97, None),
    e("Hf", "Hafnium", 178.49, None),
    e("Ta", "Tantalum", 180.95, None),
    e("W", "Tungsten", 183.84, Some(183.950_930_92)),
    e("Re", "Rhenium", 186.21, None),
    e("Os", "Osmium", 190.23, None),
    e("Ir", "Iridium", 192.22, None),
    e("Pt", "Platinum", 195.08, Some(194.964_791_7)),
    e("Au", "Gold", 196.97, Some(196.966_568_79)),
    e("Hg", "Mercury", 200.59, Some(201.970_643_4)),
    e("Tl", "Thallium", 204.38, None),
    e("Pb", "Lead", 207.2, Some(207.976_652_5)),
    e("Bi", "Bismuth", 208.98, Some(208.980_399_1)),
    e("Po", "Polonium", 209.0, None),
    e("At", "Astatine", 210.0, None),
    e("Rn", "Radon", 222.0, None),
    e("Fr", "Francium", 223.0, None),
    e("Ra", "Radium", 226.0, None),
    e("Ac", "Actinium", 227.0, None),
    e("Th", "Thorium", 232.04, None),
    e("Pa", "Protactinium", 231.04, None),
    e("U", "Uranium", 238.03, None),
    e("Np", "Neptunium", 237.0, None),
    e("Pu", "Plutonium", 244.0, None),
    e("Am", "Americium", 243.0, None),
    e("Cm", "Curium", 247.0, None),
    e("Bk", "Berkelium", 247.0, None),
    e("Cf", "Californium", 251.0, None),
    e("Es", "Einsteinium", 252.0, None),
    e("Fm", "Fermium", 257.0, None),
    e("Md", "Mendelevium", 258.0, None),
    e("No", "Nobelium", 259.0, None),
    e("Lr", "Lawrencium", 266.0, None),
    e("Rf", "Rutherfordium", 267.0, None),
    e("Db", "Dubnium", 268.0, None),
    e("Sg", "Seaborgium", 269.0, None),
    e("Bh", "Bohrium", 270.0, None),
    e("Hs", "Hassium", 269.0, None),
    e("Mt", "Meitnerium", 278.0, None),
    e("Ds", "Darmstadtium", 281.0, None),
    e("Rg", "Roentgenium", 282.0, None),
    e("Cn", "Copernicium", 285.0, None),
    e("Nh", "Nihonium", 286.0, None),
    e("Fl", "Flerovium", 289.0, None),
    e("Mc", "Moscovium", 290.0, None),
    e("Lv", "Livermorium", 293.0, None),
    e("Ts", "Tennessine", 294.0, None),
    e("Og", "Oganesson", 294.0, None),
];

impl Element {
    pub const H: Element = Element(1);
    pub const B: Element = Element(5);
    pub const C: Element = Element(6);
    pub const N: Element = Element(7);
    pub const O: Element = Element(8);
    pub const F: Element = Element(9);
    pub const P: Element = Element(15);
    pub const S: Element = Element(16);
    pub const CL: Element = Element(17);
    pub const BR: Element = Element(35);
    pub const I: Element = Element(53);

    /// The element with this atomic number, if there is one.
    pub fn from_number(z: u8) -> Option<Element> {
        (1..=118).contains(&z).then_some(Element(z))
    }

    /// The element with this symbol. Case matters past the first letter (`Co` is cobalt, `CO` is
    /// not an element), but a lowercase first letter is accepted (`cl` → Cl).
    pub fn from_symbol(s: &str) -> Option<Element> {
        let mut chars = s.chars();
        let first = chars.next()?.to_ascii_uppercase();
        let rest: String = chars.collect();
        let wanted = format!("{first}{rest}");
        TABLE.iter().position(|d| d.symbol == wanted).and_then(|i| u8::try_from(i + 1).ok()).map(Element)
    }

    pub fn number(self) -> u8 {
        self.0
    }

    fn data(self) -> &'static ElementData {
        // `Element` can only hold 1..=118, so the index is in range; fall back to hydrogen anyway.
        TABLE.get(usize::from(self.0).saturating_sub(1)).unwrap_or(&TABLE[0])
    }

    pub fn symbol(self) -> &'static str {
        self.data().symbol
    }

    pub fn name(self) -> &'static str {
        self.data().name
    }

    pub fn weight(self) -> f64 {
        self.data().weight
    }

    pub fn monoisotopic(self) -> Option<f64> {
        self.data().monoisotopic
    }

    /// CIAAW gives this element a standard atomic weight. False for Tc, Pm and Po onwards except
    /// Th, Pa and U: their `weight` is a mass number, not a measured average.
    pub fn has_standard_weight(self) -> bool {
        !matches!(self.0, 43 | 61 | 84..=89 | 93..=118)
    }

    /// The normal valences of this element, lowest first; empty for elements that never get
    /// implicit hydrogens (metals, noble gases).
    pub fn valences(self) -> &'static [u8] {
        match self.0 {
            1 => &[1],
            5 => &[3],
            6 => &[4],
            7 => &[3, 5],
            8 => &[2],
            9 => &[1],
            14 => &[4],
            15 => &[3, 5],
            16 => &[2, 4, 6],
            17 => &[1],
            33 => &[3, 5],
            34 => &[2, 4, 6],
            35 => &[1],
            53 => &[1, 3, 5],
            _ => &[],
        }
    }

    /// In the organic subset that SMILES writes without brackets.
    pub fn organic_subset(self) -> bool {
        matches!(self.0, 5 | 6 | 7 | 8 | 9 | 15 | 16 | 17 | 35 | 53)
    }
}

impl std::fmt::Display for Element {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.symbol())
    }
}

impl From<Element> for String {
    fn from(e: Element) -> String {
        e.symbol().to_string()
    }
}

impl TryFrom<String> for Element {
    type Error = String;

    fn try_from(s: String) -> Result<Element, String> {
        Element::from_symbol(&s).ok_or_else(|| format!("`{s}` is not an element symbol"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_in_atomic_number_order() {
        assert_eq!(Element::from_number(1).map(Element::symbol), Some("H"));
        assert_eq!(Element::from_number(6).map(Element::symbol), Some("C"));
        assert_eq!(Element::from_number(26).map(Element::symbol), Some("Fe"));
        assert_eq!(Element::from_number(53).map(Element::symbol), Some("I"));
        assert_eq!(Element::from_number(79).map(Element::symbol), Some("Au"));
        assert_eq!(Element::from_number(92).map(Element::symbol), Some("U"));
        assert_eq!(Element::from_number(118).map(Element::symbol), Some("Og"));
        assert_eq!(Element::from_number(0), None);
        assert_eq!(Element::from_number(119), None);
    }

    #[test]
    fn symbols_parse_with_care_for_case() {
        assert_eq!(Element::from_symbol("Cl"), Some(Element::CL));
        assert_eq!(Element::from_symbol("cl"), Some(Element::CL));
        assert_eq!(Element::from_symbol("Co").map(Element::number), Some(27));
        assert_eq!(Element::from_symbol("CO"), None);
        assert_eq!(Element::from_symbol(""), None);
        assert_eq!(Element::from_symbol("Xx"), None);
    }

    #[test]
    fn standard_weights() {
        // CIAAW abridged standard atomic weights 2024, read 2026-12-11
        assert_eq!(Element::from_symbol("Zr").unwrap().weight(), 91.222);
        assert!(!Element::from_symbol("Tc").unwrap().has_standard_weight());
        assert!(Element::from_symbol("U").unwrap().has_standard_weight());
        assert!(Element::from_symbol("Bi").unwrap().has_standard_weight());
    }

    #[test]
    fn every_symbol_round_trips() {
        for z in 1..=118 {
            let el = Element::from_number(z).unwrap();
            assert_eq!(Element::from_symbol(el.symbol()), Some(el), "{}", el.symbol());
            assert!(el.weight() > 0.0);
        }
    }
}
