"""Rebuild the small CSV slices this recipe imports, from the public 4TU archive.

Colonna, Medipati & Mercier, Nature 660, 368-372 (2026), doi 10.1038/s41586-026-11310-z.
Data: 4TU.ResearchData doi 10.4121/E29D584F-601A-43F3-A1C6-32FFE5770436, version 2.

    python3 rebuild_files.py <folder with the 26 unzipped 4TU .xlsx files> <out folder>

Each CSV is a slice of one workbook (Sheet1): cell text copied exactly as stored in the
xlsx XML, joined by commas, no arithmetic and no rounding. Most slices start with a `row`
column holding the workbook's physical row number. The script checks the SHA-256 of
every source workbook and of every slice against the values below, and also runs
four checks that do not fit in the recipe (the recipe's instruments cannot compare two
columns row by row, and whole files are too big to carry):
  * Ext. Data Fig. 7a and 7c: all 50,001 rows x 4 columns, as cell text;
  * Fig. 4b rows 2-10001 against Ext. Data Fig. 7b rows 6003-16002, sensor columns;
  * Ext. Data Fig. 7e, plateau rows (dP 0.035-0.12 bar): in how many rows each of the
    columns C (labelled w23) and D (labelled w13) lies between the other two. The
    time from sensor 1 to 3 is the sum of the times 1 to 2 and 2 to 3, so the true w13
    lies between w12 and w23.
  * Sensor 3 before its own front (Issue 04, section 6): for tests 1 to 4, a scan of
    every 1 ms window (100 samples, starting every 0.1 ms) finds, for each sensor, the
    lowest 1 ms mean before that sensor's own front, and the first 1 ms window in which
    sensor 3 is at least 1 mbar below its starting level. The recipe measures fixed
    windows; this scan checks that they are the lowest and the first, and that the
    recipe next to this script measures exactly these windows.
It exits non-zero if any SHA-256 differs, any slice has no SHA-256 here, or any check
does not give the result the Issue 04 page states. Standard library only.
"""
import hashlib
import json
import os
import re
import sys
import zipfile
import xml.etree.ElementTree as ET

NS = '{http://schemas.openxmlformats.org/spreadsheetml/2006/main}'
REF = re.compile(r'([A-Z]+)(\d+)')

RAW = {  # 4TU file -> SHA-256 of the file as downloaded
    'Fig2b_c-P_T_D6.xlsx': '3dcdfa253b6bb82f1eefde3086e0d8eed15d9ac103e9ae810f08cc64025a4929',
    'Fig4a_classical_expansion_unsteadypressurevariataion_raw data.xlsx': '8cfc09db548c0a13fa41cb263f685f34f7264b95a717fb70b57b904ab3ef6629',
    'Fig4b_nonclassical_expansion_unsteadypressurevariataion.xlsx': 'd7654dee598f86633bfe984b407cb92616f763208fd9ec45b8af8ddc07bf7380',
    'Fig4c_classical_wavespeed_vs_DeltaP.xlsx': '294580bc6d0211ddc0373c4f475f791effd339536c66ea16ff37ac4a8d3fb119',
    'Fig4d_nonclassical_wavespeed_vs_DeltaP.xlsx': 'b5d2df69369ce0c07cad3af49d7d12e0b234fe65598b48b8bced64138fba2995',
    'FigA5a_Pressure signal_just before RSW of Test2.xlsx': '31c041122a3f79873df139564358e73a9a9566db3763f78ba50da7cb4734c184',
    'FigA6a_Gamma_Effect_on_DeltaP_raw data.xlsx': 'd8676330173b99adad89f7f75ed2d64ceb5d79fd537a035886aa53c1d0c31438',
    'FigA6c_Gamma_Effect_on_Machnumber23.xlsx': 'df08d52267133b09175e6088c4e98bd77a186020073a9b5953ebb57934d79564',
    'FigA6d_Gamma_Effect_on_Machnumber13.xlsx': '8f035e89db10b83373c4568ebb8375f2c12667a18667f590a0adc84410ff4fcc',
    'FigA7a_Repeatability.xlsx': '26559074c4a02e09da6c9711b480be50b9769fcf83599a9f996672ef785e3d49',
    'FigA7b_Repeatability.xlsx': '106a33e5aaa705964c2bee80ef10c6b6f450a36a6c9db540966988e4de70659f',
    'FigA7c_Repeatability.xlsx': '11988694ba060e803b32bab5270108075d630253f3c3ed5158cf6f095019fd85',
    'FigA7d_Repeatability.xlsx': 'b5d2df69369ce0c07cad3af49d7d12e0b234fe65598b48b8bced64138fba2995',
    'FigA7e_Repeatability.xlsx': '96dc4bf6f8c542f99b77d55ba0968fde09e56c8a3ad9f5e623b4ff4a0f121196',
    'FigA7f_Repeatability.xlsx': 'cdb3650f2ae2be3a6184a0cb6fbb6f64face84106cb4ae5272c76f303205f073',
}

# slice -> (workbook, columns, [(first_row, last_row)], header_row, leading row column?)
SLICES = {
    'fig4b_test7_pressure.csv': ('Fig4b_nonclassical_expansion_unsteadypressurevariataion.xlsx', 'ABCD', [(2, 2201)], 1, True),
    'fig4b_sensors_602-1101.csv': ('Fig4b_nonclassical_expansion_unsteadypressurevariataion.xlsx', 'BCD', [(602, 1101)], 1, False),
    'figA7b_sensors_6603-7102.csv': ('FigA7b_Repeatability.xlsx', 'BCD', [(6603, 7102)], 1, False),
    'figA7a_test6_pressure.csv': ('FigA7a_Repeatability.xlsx', 'ABCD', [(2, 301), (6301, 8000)], 1, True),
    'figA7c_pressure_6501-7000.csv': ('FigA7c_Repeatability.xlsx', 'ABCD', [(6501, 7000)], 1, True),
    'figA6a_raw_test3_pressure.csv': ('FigA6a_Gamma_Effect_on_DeltaP_raw data.xlsx', 'HIJK', [(2, 301), (3201, 4500)], 1, True),
    'figA6a_raw_test4_pressure.csv': ('FigA6a_Gamma_Effect_on_DeltaP_raw data.xlsx', 'NOPQ', [(2, 301), (2801, 4300)], 1, True),
    'fig4a_raw_test1_pressure.csv': ('Fig4a_classical_expansion_unsteadypressurevariataion_raw data.xlsx', 'ABCD', [(2, 1600)], 1, True),
    'figA6a_raw_test2label_pressure.csv': ('FigA6a_Gamma_Effect_on_DeltaP_raw data.xlsx', 'BCDE', [(2, 601)], 1, True),
    'fig4c_test1_speeds.csv': ('Fig4c_classical_wavespeed_vs_DeltaP.xlsx', 'ABCD', [(2, 689)], 1, True),
    'fig4d_test7_speeds.csv': ('Fig4d_nonclassical_wavespeed_vs_DeltaP.xlsx', 'ABCD', [(2, 822)], 1, True),
    'figA7d_speeds.csv': ('FigA7d_Repeatability.xlsx', 'ABCD', [(2, 822)], 1, True),
    'figA7e_speeds.csv': ('FigA7e_Repeatability.xlsx', 'ABCD', [(2, 1002)], 1, True),
    'figA7f_speeds.csv': ('FigA7f_Repeatability.xlsx', 'BCDE', [(2, 243)], 1, True),
    'figA7f_sidetable_w12.csv': ('FigA7f_Repeatability.xlsx', 'IJK', [(3, 4)], 2, True),
    'figA7f_sidetable_w23.csv': ('FigA7f_Repeatability.xlsx', 'MNO', [(3, 4)], 2, True),
    'figA7f_sidetable_w13.csv': ('FigA7f_Repeatability.xlsx', 'QRS', [(3, 4)], 2, True),
    'figA6c_M23_test2.csv': ('FigA6c_Gamma_Effect_on_Machnumber23.xlsx', 'BC', [(2, 844)], 1, True),
    'figA6d_M13_test2.csv': ('FigA6d_Gamma_Effect_on_Machnumber13.xlsx', 'BC', [(2, 844)], 1, True),
    'figA6d_M13_test3.csv': ('FigA6d_Gamma_Effect_on_Machnumber13.xlsx', 'EF', [(2, 830)], 1, True),
    'figA6d_M13_test4.csv': ('FigA6d_Gamma_Effect_on_Machnumber13.xlsx', 'HI', [(2, 776)], 1, True),
    'fig2b_model.csv': ('Fig2b_c-P_T_D6.xlsx', 'BC', [(2, 26)], 1, True),
    'fig2b_measured.csv': ('Fig2b_c-P_T_D6.xlsx', 'FG', [(2, 14)], 1, True),
    'figA5a_raw_test2_pressure.csv': ('FigA5a_Pressure signal_just before RSW of Test2.xlsx', 'ABCD', [(2, 501), (2401, 4501)], 1, True),
    'figA6a_raw_test3_pressure_27-45ms.csv': ('FigA6a_Gamma_Effect_on_DeltaP_raw data.xlsx', 'HIJK', [(2701, 4500)], 1, True),
    'figA6a_raw_test4_pressure_23-41ms.csv': ('FigA6a_Gamma_Effect_on_DeltaP_raw data.xlsx', 'NOPQ', [(2301, 4100)], 1, True),
}
SLICE_SHA = {  # SHA-256 of each slice as imported by the recipe
    'fig2b_measured.csv': '1276806c6fa8e71469968a5c69c5aa5fcf2d1a3e4fd513a6ca0483a36f8214e1',
    'fig2b_model.csv': '181315844a9e54083b9f39e7dbb413c06b148263e4578fc7627d6ad52e055fe7',
    'fig4a_raw_test1_pressure.csv': 'e95b9a5125ec519450aea8d9be786b7fe3ab31d9ed576f4890083789a693851c',
    'fig4b_sensors_602-1101.csv': 'b21b6fcfa784ca15026b0e2be514ce9367b7a305346223cacb8e37c2661c5fe1',
    'fig4b_test7_pressure.csv': '17786dd8378dc87f66f5a2de69ecc6814ea2e02454d89c19d37a6f49601cd9ea',
    'fig4c_test1_speeds.csv': '7db948438596e5fb2a33c477c3719ea902bca6f1fb479308365be1400e93d96d',
    'fig4d_test7_speeds.csv': '2bee6b44bf3588739124dff775401990e4da30dd3d91ba0d924d23f761694406',
    'figA6a_raw_test2label_pressure.csv': 'a44cfacacd1f1f89c52902be6432e14cc95d1bebf1ad92c2fdb7f813f18ce91b',
    'figA6a_raw_test3_pressure.csv': '1e0fe76c367e9c175ee7635a0f11c387b1a7749b2adbdfbb5514beeec4267be6',
    'figA6a_raw_test4_pressure.csv': 'b39362b913e30ef29e5a3a7f14ba913c2c622315d2c044c623d7f1068354cf0e',
    'figA6c_M23_test2.csv': 'c9f352b4f5cdc02baad992f62f066f6d5f734d6a36ad1f530850302dc1586200',
    'figA6d_M13_test2.csv': '87447bb9eba68698fc2f88052a48e46f9ce9d086e35dfa5256fbe2a1410e50a3',
    'figA6d_M13_test3.csv': '44d783c702ec5555ea7d200a67a76773067fea14823194f51fd3f59bb7d3f424',
    'figA6d_M13_test4.csv': 'fc7decc3b326632557a5c0dd6ae018c394fa424a171aa4c9489851ead07e0287',
    'figA7a_test6_pressure.csv': 'c62a0065d577feb1d78568b7fbe86fe144e4daabbf292eaa60336601c0053e5f',
    'figA7b_sensors_6603-7102.csv': 'b21b6fcfa784ca15026b0e2be514ce9367b7a305346223cacb8e37c2661c5fe1',
    'figA7c_pressure_6501-7000.csv': '5bc92ce7c6cf7d09175f8bb8ea495a9c0c170d4f9dafd874a59d3e7b945640b4',
    'figA7d_speeds.csv': '2bee6b44bf3588739124dff775401990e4da30dd3d91ba0d924d23f761694406',
    'figA7e_speeds.csv': '670c5e63bb72c7628bc74a0d99b3fe820a691b532185a3dcccfff22fd4b1cb5c',
    'figA7f_sidetable_w12.csv': 'cee52e969c74e72ff48f358516203fdad04f3ba53a56c6dbb2a3519dd50452bb',
    'figA7f_sidetable_w13.csv': 'c4298b51d35df0566e24b112227eb841d218bb9c613788e200a3071bdc48b738',
    'figA7f_sidetable_w23.csv': '368e2d5ac955054d30fcdd3c460c70dde6e6db4562d107f80591c11b601b30f1',
    'figA7f_speeds.csv': 'f9b653f912b9eedcf2dc2da6020186f4efef722014b4d449f45b274a333dc929',
    'figA5a_raw_test2_pressure.csv': '3f1dd48fb1262e6b72d2d80cf274919844b6296a357b6b82f8809ec8be43f944',
    'figA6a_raw_test3_pressure_27-45ms.csv': '84f0965b27dafbce3e42f9310c051bd2816cac1f65d5a7ea479815989899fda2',
    'figA6a_raw_test4_pressure_23-41ms.csv': 'e08ae25930d940aae7b69e0b20e2f158c576697496b6fea66b26eab6ea0993f1',
}


def sha_bytes(b):
    return hashlib.sha256(b).hexdigest()


def read_sheet(path):
    """cells[column letters][row] = cell text exactly as stored (first sheet)."""
    z = zipfile.ZipFile(path)
    ss = []
    if 'xl/sharedStrings.xml' in z.namelist():
        for si in ET.fromstring(z.read('xl/sharedStrings.xml')).findall(NS + 'si'):
            ss.append(''.join(t.text or '' for t in si.iter(NS + 't')))
    wb = ET.fromstring(z.read('xl/workbook.xml'))
    rels = {r.get('Id'): r.get('Target') for r in ET.fromstring(z.read('xl/_rels/workbook.xml.rels'))}
    first = next(wb.iter(NS + 'sheet'))
    target = rels[first.get('{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id')].lstrip('/')
    if not target.startswith('xl/'):
        target = 'xl/' + target
    cells = {}
    with z.open(target) as fh:
        for _, el in ET.iterparse(fh, events=('end',)):
            if el.tag == NS + 'c':
                col, row = REF.match(el.get('r')).groups()
                t, v = el.get('t'), el.find(NS + 'v')
                if t == 's' and v is not None:
                    val = ss[int(v.text)]
                elif t == 'inlineStr':
                    val = ''.join(x.text or '' for x in el.iter(NS + 't'))
                else:
                    val = v.text if v is not None else None
                if val is not None:
                    cells.setdefault(col, {})[int(row)] = val
            elif el.tag == NS + 'row':
                el.clear()
    return cells


def slice_text(cells, cols, ranges, header_row, rowcol):
    lines = [','.join((['row'] if rowcol else []) + [cells[c][header_row] for c in cols])]
    for a, b in ranges:
        for r in range(a, b + 1):
            lines.append(','.join(([str(r)] if rowcol else []) + [cells[c][r] for c in cols]))
    return '\n'.join(lines) + '\n'


def block_sha(cells, cols, a, b):
    return sha_bytes('\n'.join(','.join(cells[c].get(r, '') for c in cols) for r in range(a, b + 1)).encode())


# Sensor 3 before its own front. Per run: (baseline slice, last baseline row, scan slice,
# first row searched for fronts, scale to bar). Test 3's block is pressure / 8.9 bar.
DIP_RUNS = {
    'test 1': ('fig4a_raw_test1_pressure.csv', 301, 'fig4a_raw_test1_pressure.csv', 302, 1.0),
    'test 2': ('figA5a_raw_test2_pressure.csv', 501, 'figA5a_raw_test2_pressure.csv', 2401, 1.0),
    'test 3': ('figA6a_raw_test3_pressure.csv', 301, 'figA6a_raw_test3_pressure_27-45ms.csv', 2701, 8.9),
    'test 4': ('figA6a_raw_test4_pressure.csv', 301, 'figA6a_raw_test4_pressure_23-41ms.csv', 2301, 1.0),
}
# First workbook row of each 1 ms window the recipe measures: sensor 3's onset window,
# then the lowest window of sensors 1, 2 and 3.
DIP_ROWS = {
    'test 1': (535, 465, 235, 965),
    'test 2': (2851, 2911, 2691, 3431),
    'test 3': (2909, 2889, 2839, 3439),
    'test 4': (2511, 2671, 2981, 2841),
}


def read_slice(path):
    rows = {}
    with open(path) as fh:
        next(fh)
        for line in fh:
            r, t, a, b, c = line.rstrip('\n').split(',')
            rows[int(r)] = (float(t), float(a), float(b), float(c))
    return rows


def dip_scan(out):
    """Lowest 1 ms mean of each sensor before its own front, and sensor 3's onset."""
    bad = 0
    for run, (bfile, blast, sfile, first, scale) in DIP_RUNS.items():
        b = read_slice(os.path.join(out, bfile))
        base = [sum(v[k] for r, v in b.items() if r <= blast) / sum(1 for r in b if r <= blast) for k in (1, 2, 3)]
        d = read_slice(os.path.join(out, sfile))
        rows = sorted(r for r in d if r >= first)
        front = []  # first row at least 0.1 bar below the starting level
        for k in (1, 2, 3):
            front.append(next(r for r in rows if d[r][k] < base[k - 1] - 0.1 / scale))
        mean = lambda k, a: sum(d[r][k] for r in range(a, a + 100)) / 100
        w0 = front[0] - 500  # scan starts 5 ms before the front reaches sensor 1
        low = []
        for k in (1, 2, 3):
            starts = range(w0, front[k - 1] - 100 - 99 + 1, 10)  # window ends >= 1 ms before own front
            a = min(starts, key=lambda a: mean(k, a))
            low.append((a, (mean(k, a) - base[k - 1]) * scale * 1e3))
        onset = next(a for a in range(w0, front[2], 10) if (mean(3, a) - base[2]) * scale * 1e3 <= -1.0)
        lead = (d[front[0]][0] - d[onset + 99][0]) * 1e3
        got = (onset, low[0][0], low[1][0], low[2][0])
        want = DIP_ROWS.get(run)
        print(f'{run}: fronts at rows {front}; lowest 1 ms below start, mbar: '
              + ', '.join(f'sensor {k + 1} {low[k][1]:.1f} (rows {low[k][0]}-{low[k][0] + 99})' for k in range(3))
              + f'; sensor 3 first 1 mbar low in rows {onset}-{onset + 99}, ending {lead:.2f} ms before the front reaches sensor 1 ->',
              'as in the recipe' if got == want else f'NOT as in the recipe {want}')
        bad += got != want or onset == w0
    # The recipe next to this script must measure exactly these 1 ms windows.
    recipe = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'nature-660-rarefaction-shock.json')))
    used = set()
    for st in recipe['steps']:
        w = {(c['op'], c['value']) for c in st.get('inputs', {}).get('where', []) if c.get('col') == 'row'}
        lo = [v for op, v in w if op == 'ge']
        if len(w) == 2 and lo and ('le', lo[0] + 99) in w:
            used.add((st['inputs']['file'].split('/')[-1], lo[0]))
    wanted = {(DIP_RUNS[run][2], a) for run, rows in DIP_ROWS.items() for a in rows}
    print(f'1 ms windows measured in the recipe: {len(used)}, scanned here: {len(wanted)} ->', 'the same' if used == wanted else 'different')
    bad += used != wanted
    return bad


def main(src, out):
    os.makedirs(out, exist_ok=True)
    bad = 0
    for f, want in RAW.items():
        got = sha_bytes(open(os.path.join(src, f), 'rb').read())
        print(('ok  ' if got == want else 'BAD ') + f'{got[:16]}  {f}')
        bad += got != want
    cache = {}
    for name, (wb, cols, ranges, hr, rowcol) in SLICES.items():
        cells = cache.setdefault(wb, read_sheet(os.path.join(src, wb)))
        text = slice_text(cells, cols, ranges, hr, rowcol)
        open(os.path.join(out, name), 'w').write(text)
        h = sha_bytes(text.encode())
        want = SLICE_SHA.get(name)
        print(('NONE' if want is None else ('ok  ' if h == want else 'BAD ')) + f'{h[:16]}  {name}')
        bad += h != want
    a7a, a7c = cache.get('FigA7a_Repeatability.xlsx') or read_sheet(os.path.join(src, 'FigA7a_Repeatability.xlsx')), \
        read_sheet(os.path.join(src, 'FigA7c_Repeatability.xlsx'))
    ha, hc = block_sha(a7a, 'ABCD', 1, 50001), block_sha(a7c, 'ABCD', 1, 50001)
    print(f'Ext. Data Fig. 7a vs 7c, rows 1-50001, A:D cell text: {ha[:16]} vs {hc[:16]} ->', 'identical' if ha == hc else 'different')
    f4b, a7b = cache['Fig4b_nonclassical_expansion_unsteadypressurevariataion.xlsx'], cache['FigA7b_Repeatability.xlsx']
    h4, h7 = block_sha(f4b, 'BCD', 2, 10001), block_sha(a7b, 'BCD', 6003, 16002)
    print(f'Fig. 4b rows 2-10001 vs Ext. Data Fig. 7b rows 6003-16002, B:D: {h4[:16]} vs {h7[:16]} ->', 'identical' if h4 == h7 else 'different')
    bad += ha != hc
    bad += h4 != h7
    a7e = cache['FigA7e_Repeatability.xlsx']
    rows = [r for r in sorted(a7e['A']) if r > 1 and 0.035 <= float(a7e['A'][r]) <= 0.12]
    c_between = d_between = 0
    for r in rows:
        b, c, d = (float(a7e[k][r]) for k in 'BCD')
        c_between += min(b, d) < c < max(b, d)
        d_between += min(b, c) < d < max(b, c)
    print(f'Ext. Data Fig. 7e, dP 0.035-0.12 bar, {len(rows)} rows: column C (labelled {a7e["C"][1]}) lies between the other two in '
          f'{c_between}, column D (labelled {a7e["D"][1]}) in {d_between} ->',
          'column C holds w13' if (c_between, d_between) == (len(rows), 0) else 'not as stated')
    bad += (len(rows), c_between, d_between) != (144, 144, 0)
    bad += dip_scan(out)
    return 1 if bad else 0


if __name__ == '__main__':
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1], sys.argv[2]))
