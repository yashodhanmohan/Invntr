# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2", "scipy==1.16.1", "scikit-fem==11.0.0", "gmsh==4.14.0", "pyamg==5.2.1"]
# ///
"""Bench instrument `fea3d`: linear elastic stress and deflection of a 3D solid part.

Geometry and mesh: gmsh (OpenCASCADE kernel) builds the part from simple shapes or reads a STEP
file, and meshes it with quadratic (10-node, curved) tetrahedra. Solver: scikit-fem assembles
linear elasticity on those elements; scipy (direct) or pyamg (smoothed aggregation + CG, with
the six rigid-body modes) solves it. Nothing here is a homemade element.

Supports and loads pick CAD faces (not mesh nodes), by plane, box or hole, so a refined mesh
selects exactly the same faces. The mesh convergence check follows fea2d's (crates/fea/src/
convergence.rs, the 3D variant): each peak is solved again with a ball of finer elements around
it (h/2, h/4) and judged converged (last change under 2 %), not converged, or singular (still
growing, slope of ln sigma against -ln h at least 0.1).
"""
import json
import math
import os
import sys
import time

# One thread for BLAS and friends, set before numpy loads: sums in a fixed order, so a replay
# gives the same bytes.
for _v in ("OMP_NUM_THREADS", "OPENBLAS_NUM_THREADS", "MKL_NUM_THREADS", "VECLIB_MAXIMUM_THREADS", "NUMEXPR_NUM_THREADS"):
    os.environ[_v] = "1"

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "_lib"))

TOLERANCE = 0.02  # last refinement's relative change that counts as converged (as fea2d)
SINGULAR_SLOPE = 0.1  # growth exponent at or above this is a singularity (as fea2d)
SHRINKING = 0.6  # Richardson offered while the change shrinks by at least this factor
LEVELS = [0.5, 0.25]  # refinement levels of the check (as fea2d's LEVELS_3D)
WINDOW = 1.5  # refinement ball radius, in base element sizes at the point (as fea2d's WINDOW_3D)
READ_RADIUS = 1.0  # peak read within this many study element sizes of the point (as fea2d)
NEAR_SUPPORT = 1.5  # "away from supports" means farther than this many element sizes (as fea2d)
MAX_NODES_CHECK = 400_000  # larger meshes skip the convergence check


class InputError(Exception):
    def __init__(self, error, hint=None):
        super().__init__(error)
        self.error, self.hint = error, hint


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


def clean(v):
    """JSON without NaN or infinity (null instead), numpy turned into plain numbers."""
    if isinstance(v, dict):
        return {k: clean(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [clean(x) for x in v]
    if isinstance(v, np.ndarray):
        return clean(v.tolist())
    if isinstance(v, (np.floating, float)):
        f = float(v)
        return f if math.isfinite(f) else None
    if isinstance(v, (np.integer,)):
        return int(v)
    if isinstance(v, np.bool_):
        return bool(v)
    return v


# ---------------------------------------------------------------------------------------------
# Geometry (gmsh OCC)

AXES = {"x": (1.0, 0.0, 0.0), "y": (0.0, 1.0, 0.0), "z": (0.0, 0.0, 1.0)}


def axis_vec(a, name):
    if isinstance(a, str):
        if a not in AXES:
            raise InputError(f"{name}: axis '{a}' is not x, y or z", "give \"x\", \"y\", \"z\" or a vector [ax, ay, az]")
        return np.array(AXES[a])
    v = np.asarray(a, float)
    if v.shape != (3,) or not np.all(np.isfinite(v)) or np.linalg.norm(v) == 0:
        raise InputError(f"{name}: axis {a} is not a non-zero vector of 3 numbers", None)
    return v / np.linalg.norm(v)


def pos(v, name, n=3):
    try:
        x = float(v)
    except (TypeError, ValueError):
        raise InputError(f"{name} must be a number, got {v!r}", None)
    if not (math.isfinite(x) and x > 0):
        raise InputError(f"{name} must be a positive number, got {v}", None)
    return x


def point(v, name, n=3):
    a = np.asarray(v, float) if isinstance(v, (list, tuple)) else None
    if a is None or a.shape != (n,) or not np.all(np.isfinite(a)):
        raise InputError(f"{name} must be a list of {n} numbers, got {v!r}", None)
    return a


def build_part(gmsh, part, step_path):
    """Adds the part to the OCC model; returns the volume tags."""
    occ = gmsh.model.occ
    kind = part.get("kind")
    if kind == "box":
        size = point(part.get("size"), "part.size")
        if np.any(size <= 0):
            raise InputError(f"part.size must be three positive lengths, got {part.get('size')}", None)
        o = point(part.get("origin", [0, 0, 0]), "part.origin")
        return [occ.addBox(*o, *size)]
    if kind in ("cylinder", "tube"):
        L = pos(part.get("length"), "part.length")
        ax = axis_vec(part.get("axis", "z"), "part.axis")
        base = point(part.get("base", [0, 0, 0]), "part.base")
        ang = math.radians(float(part.get("angle_deg", 360)))
        if not (0 < ang <= 2 * math.pi):
            raise InputError(f"part.angle_deg must be in (0, 360], got {part.get('angle_deg')}", "a quarter model is 90")
        full = ang >= 2 * math.pi - 1e-12
        d = ax * L
        if kind == "cylinder":
            r = pos(part.get("radius"), "part.radius")
            return [occ.addCylinder(*base, *d, r) if full else occ.addCylinder(*base, *d, r, angle=ang)]
        ri, ro = pos(part.get("inner_radius"), "part.inner_radius"), pos(part.get("outer_radius"), "part.outer_radius")
        if ri >= ro:
            raise InputError(f"part.inner_radius ({ri}) must be smaller than part.outer_radius ({ro})", None)
        a = occ.addCylinder(*base, *d, ro) if full else occ.addCylinder(*base, *d, ro, angle=ang)
        b = occ.addCylinder(*base, *d, ri) if full else occ.addCylinder(*base, *d, ri, angle=ang)
        out, _ = occ.cut([(3, a)], [(3, b)])
        return [t for dim, t in out if dim == 3]
    if kind == "extrude":
        return extrude(gmsh, part)
    if kind == "step":
        if part.get("sample"):
            name = str(part["sample"])
            path = os.path.join(HERE, "samples", name)
            if "/" in name or ".." in name or not os.path.exists(path):
                have = sorted(os.listdir(os.path.join(HERE, "samples")))
                raise InputError(f"part.sample '{name}' is not one of the instrument's samples", f"samples: {', '.join(have)}")
        elif step_path:
            path = step_path
        else:
            raise InputError("part.kind is \"step\" but no STEP file was given", "pass step=\"@<run>/<file>.step\" (bring a file in with bench import)")
        gmsh.option.setString("Geometry.OCCTargetUnit", "MM")
        try:
            ents = occ.importShapes(path)
        except Exception as e:  # gmsh raises a plain Exception with its log
            raise InputError(f"the STEP file could not be read: {e}", "check it is a STEP (AP203/AP214/AP242) solid")
        vols = [t for d, t in ents if d == 3]
        if not vols:
            raise InputError("the STEP file has no solid (only surfaces or curves)", "export the part as a solid body")
        if len(vols) > 1:
            occ.synchronize()
            out, _ = occ.fragment([(3, vols[0])], [(3, v) for v in vols[1:]])
            vols = [t for d, t in out if d == 3]
        return vols
    raise InputError(f"part.kind '{kind}' is not known", "use box, cylinder, tube, extrude or step")


def extrude(gmsh, part):
    """A 2D profile (outline plus holes) extruded along z through `thickness`, from z0 (default
    -thickness/2, so the mid-plane is z = 0). Holes are true circles; `fillets` round the
    outline's vertical edges at the given corners with true arcs."""
    occ = gmsh.model.occ
    t = pos(part.get("thickness"), "part.thickness")
    z0 = float(part.get("z0", -t / 2))
    outline = part.get("outline")
    if not isinstance(outline, list) or len(outline) < 3:
        raise InputError("part.outline must be a list of at least 3 points [x, y]", None)
    pts = [point(p, f"part.outline[{i}]", 2) for i, p in enumerate(outline)]
    tags = [occ.addPoint(p[0], p[1], z0) for p in pts]
    lines = [occ.addLine(tags[i], tags[(i + 1) % len(tags)]) for i in range(len(tags))]
    face = occ.addPlaneSurface([occ.addCurveLoop(lines)])
    vol = [t_ for d, t_ in occ.extrude([(2, face)], 0, 0, t) if d == 3]
    occ.synchronize()
    fillets = part.get("fillets", [])
    for i, f in enumerate(fillets):
        at = point(f.get("at"), f"part.fillets[{i}].at", 2)
        r = pos(f.get("radius"), f"part.fillets[{i}].radius")
        edge = None
        for d, c in gmsh.model.getEntities(1):
            b = gmsh.model.getBoundingBox(1, c)
            if abs(b[0] - at[0]) < 1e-6 and abs(b[3] - at[0]) < 1e-6 and abs(b[1] - at[1]) < 1e-6 and abs(b[4] - at[1]) < 1e-6 and b[5] - b[2] > 0.5 * t:
                edge = c
        if edge is None:
            raise InputError(f"part.fillets[{i}]: no outline corner at {f.get('at')}", "give a corner of the outline exactly")
        vol = [t_ for d, t_ in occ.fillet(vol, [edge], [r]) if True]
        occ.synchronize()
    holes = part.get("holes", [])
    if holes:
        cyl = []
        for i, h in enumerate(holes):
            c = point(h.get("center"), f"part.holes[{i}].center", 2)
            r = pos(h.get("radius"), f"part.holes[{i}].radius")
            cyl.append((3, occ.addCylinder(c[0], c[1], z0 - t, 0, 0, 3 * t, r)))
        out, _ = occ.cut([(3, v) for v in vol], cyl)
        vol = [t_ for d, t_ in out if d == 3]
    return vol


# ---------------------------------------------------------------------------------------------
# Face selectors: which CAD faces a support or load acts on

def describe(sel):
    return json.dumps(sel, separators=(",", ":"))


def face_matches(sel, nodes, scale):
    """`nodes`: the face's mesh nodes (on the true surface). Every node must satisfy the selector."""
    tol = 1e-6 * scale + float(sel.get("tol", 0.0))
    if "plane" in sel:
        ax = sel["plane"]
        if ax not in AXES:
            raise InputError(f"selector {describe(sel)}: plane must be \"x\", \"y\" or \"z\"", "{\"plane\": \"x\", \"at\": 0} is the face at x = 0")
        k = "xyz".index(ax)
        return bool(np.all(np.abs(nodes[:, k] - float(sel.get("at", 0.0))) <= tol))
    if "box" in sel:
        b = sel["box"]
        lo, hi = point(b.get("min"), "selector box.min"), point(b.get("max"), "selector box.max")
        return bool(np.all((nodes >= lo - tol) & (nodes <= hi + tol)))
    if "hole" in sel:
        h = sel["hole"]
        c = point(h.get("center"), "selector hole.center", len(h.get("center", [])) if len(h.get("center", [])) in (2, 3) else 3)
        c = np.append(c, 0.0) if len(c) == 2 else c
        ax = axis_vec(h.get("axis", "z"), "selector hole.axis")
        r = pos(h.get("radius"), "selector hole.radius")
        d = nodes - c
        radial = d - np.outer(d @ ax, ax)
        rr = np.linalg.norm(radial, axis=1)
        return bool(np.all(np.abs(rr - r) <= max(tol, 1e-4 * r)))
    raise InputError(f"selector {describe(sel)} is not known", "use {\"plane\": \"x\", \"at\": 0}, {\"box\": {\"min\": [...], \"max\": [...]}} or {\"hole\": {\"center\": [x, y, z], \"axis\": \"z\", \"radius\": r}}")


# ---------------------------------------------------------------------------------------------
# Mesh, assemble, solve

def make_mesh(gmsh, req, step_path, h, balls=()):
    """Builds and meshes the part; returns the mesh data the solver needs."""
    gmsh.clear()
    gmsh.model.add("part")
    vols = build_part(gmsh, req["part"], step_path)
    gmsh.model.occ.synchronize()
    gmsh.option.setNumber("Mesh.MeshSizeMax", h)
    gmsh.option.setNumber("Mesh.MeshSizeMin", 0.0)
    gmsh.option.setNumber("Mesh.MeshSizeFromCurvature", float(req.get("curve_elements", 24)))
    gmsh.option.setNumber("Mesh.ElementOrder", 2)
    gmsh.option.setNumber("Mesh.HighOrderOptimize", 1)
    gmsh.option.setNumber("Mesh.Algorithm3D", 1)
    gmsh.option.setNumber("Mesh.Optimize", 1)
    gmsh.option.setNumber("Mesh.RandomSeed", 1)
    if balls:
        fields = []
        for c, radius, size in balls:
            f = gmsh.model.mesh.field.add("Ball")
            gmsh.model.mesh.field.setNumber(f, "Radius", radius)
            gmsh.model.mesh.field.setNumber(f, "Thickness", radius)
            gmsh.model.mesh.field.setNumber(f, "VIn", size)
            gmsh.model.mesh.field.setNumber(f, "VOut", h)
            gmsh.model.mesh.field.setNumber(f, "XCenter", c[0])
            gmsh.model.mesh.field.setNumber(f, "YCenter", c[1])
            gmsh.model.mesh.field.setNumber(f, "ZCenter", c[2])
            fields.append(f)
        m = gmsh.model.mesh.field.add("Min")
        gmsh.model.mesh.field.setNumbers(m, "FieldsList", fields)
        gmsh.model.mesh.field.setAsBackgroundMesh(m)
    gmsh.model.mesh.generate(3)

    tags, coords, _ = gmsh.model.mesh.getNodes()
    coords = coords.reshape(-1, 3)
    index = np.full(int(tags.max()) + 1, -1, dtype=np.int64)
    index[tags.astype(np.int64)] = np.arange(len(tags))
    etypes, etags, enodes = gmsh.model.mesh.getElements(3)
    tets, tet_tags = [], []
    for et, eg, en in zip(etypes, etags, enodes):
        if et != 11:  # 10-node tetrahedron
            raise InputError("the mesher produced elements other than quadratic tetrahedra", "simplify the part")
        tets.append(index[en.astype(np.int64)].reshape(-1, 10))
        tet_tags.append(eg)
    tet10 = np.concatenate(tets)
    tet_tags = np.concatenate(tet_tags)
    if len(tet10) == 0:
        raise InputError("the part produced no volume elements", "check the part is a closed solid and mesh_size is smaller than it")

    # Element quality (gmsh's scaled inverse condition number, 1 = regular, <= 0 = inverted).
    q = np.asarray(gmsh.model.mesh.getElementQualities(tet_tags, "minSICN"))
    # Faces of the part: their mesh triangles (corner nodes) and their nodes.
    faces = {}
    for _, s in gmsh.model.getEntities(2):
        ft, fg, fn = gmsh.model.mesh.getElements(2, s)
        tri = np.concatenate([index[n.astype(np.int64)].reshape(-1, 6) for n in fn]) if len(fn) else np.zeros((0, 6), np.int64)
        ntag, _, _ = gmsh.model.mesh.getNodes(2, s, includeBoundary=True)
        faces[s] = {"tri6": tri, "nodes": coords[index[ntag.astype(np.int64)]]}
    # CAD edges, for the scene's outline.
    edges = []
    for _, c in gmsh.model.getEntities(1):
        _, _, en = gmsh.model.mesh.getElements(1, c)
        for n in en:
            seg = index[n.astype(np.int64)].reshape(-1, 3)
            edges.append(seg)
    edges = np.concatenate(edges) if edges else np.zeros((0, 3), np.int64)
    bb = np.array(gmsh.model.getBoundingBox(-1, -1)).reshape(2, 3)
    return {"coords": coords, "tet10": tet10, "quality": q, "faces": faces, "edges": edges, "bbox": bb, "volumes": vols}


def solve(gmsh, req, step_path, h, balls=()):
    from scipy.sparse.linalg import spsolve
    from scipy.spatial import cKDTree
    from skfem import Basis, ElementTetP2, ElementVector, FacetBasis, LinearForm, MeshTet1, MeshTet2, asm, condense
    from skfem.helpers import dot
    from skfem.models.elasticity import lame_parameters, linear_elasticity

    t0 = time.time()
    md = make_mesh(gmsh, req, step_path, h, balls)
    log = lambda what: print(f"[fea3d] {what}: {time.time() - t0:.1f} s", file=sys.stderr, flush=True)
    log(f"meshed ({len(md['tet10'])} tets)")
    coords, tet10 = md["coords"], md["tet10"]
    scale = float(np.linalg.norm(md["bbox"][1] - md["bbox"][0]))

    # gmsh numbers all nodes together; skfem wants the corner nodes first, then one node per edge.
    corners = np.unique(tet10[:, :4])
    cmap = np.full(len(coords), -1, np.int64)
    cmap[corners] = np.arange(len(corners))
    t = cmap[tet10[:, :4]].T.copy()
    p = coords[corners].T.copy()
    m1 = MeshTet1(p, t)
    # gmsh's tet10 mid-nodes 4..9 sit on edges (0,1), (1,2), (2,0), (3,0), (3,2), (3,1).
    gpairs = [(0, 1), (1, 2), (2, 0), (3, 0), (3, 2), (3, 1)]
    mid = {}
    for k, (a, b) in enumerate(gpairs):
        va, vb = cmap[tet10[:, a]], cmap[tet10[:, b]]
        lo, hi = np.minimum(va, vb), np.maximum(va, vb)
        for key, node in zip(zip(lo.tolist(), hi.tolist()), tet10[:, 4 + k].tolist()):
            mid[key] = node
    e = m1.edges
    try:
        mid_nodes = np.array([mid[(int(a), int(b))] for a, b in zip(np.minimum(e[0], e[1]), np.maximum(e[0], e[1]))])
    except KeyError:
        raise InputError("internal: an element edge has no mid-node", None)
    # Check the mapping: each mid-node lies near the middle of its edge.
    pa, pb, pm = p[:, e[0]].T, p[:, e[1]].T, coords[mid_nodes]
    off = np.linalg.norm(pm - 0.5 * (pa + pb), axis=1) / np.maximum(np.linalg.norm(pb - pa, axis=1), 1e-300)
    if off.max() > 0.25:
        raise InputError("internal: the quadratic mesh's mid-nodes do not match its edges", None)
    mesh = MeshTet2(doflocs=np.hstack([p, pm.T]), t=t, sort_t=False)

    E = pos(req["material"].get("E"), "material.E")
    nu = float(req["material"].get("nu"))
    if not (-1 < nu < 0.5):
        raise InputError(f"material.nu must be between -1 and 0.5, got {nu}", "steel 0.3, aluminium 0.33")
    lam, mu = lame_parameters(E, nu)
    ev = ElementVector(ElementTetP2())
    basis = Basis(mesh, ev, intorder=2)
    K = asm(linear_elasticity(lam, mu), basis)
    log(f"assembled ({K.shape[0]} dofs)")
    ndof = K.shape[0]

    # Node table: scalar P2 numbering (corners, then edges), and each node's three dofs.
    sb = Basis(mesh, ElementTetP2(), intorder=2)
    nn = sb.N
    node_xyz = np.zeros((nn, 3))
    node_xyz[sb.nodal_dofs[0]] = p.T
    node_xyz[sb.edge_dofs[0]] = pm
    D = np.zeros((nn, 3), np.int64)
    for c in range(3):
        D[sb.nodal_dofs[0], c] = basis.nodal_dofs[c]
        D[sb.edge_dofs[0], c] = basis.edge_dofs[c]

    # skfem facets of the boundary, keyed by their sorted corner vertices.
    bf = mesh.boundary_facets()
    fkey = {tuple(sorted(mesh.facets[:, f].tolist())): f for f in bf}

    def select(sel, what):
        if not isinstance(sel, dict):
            raise InputError(f"{what}: 'at' must be a selector object, got {sel!r}", "{\"plane\": \"x\", \"at\": 0}")
        chosen = [s for s, fd in md["faces"].items() if len(fd["nodes"]) and face_matches(sel, fd["nodes"], scale)]
        if not chosen:
            raise InputError(f"{what}: the selector {describe(sel)} picks no face of the part", f"the part spans {np.round(md['bbox'][0], 4).tolist()} to {np.round(md['bbox'][1], 4).tolist()}; a face is picked only when all of it satisfies the selector")
        facets = []
        for s in chosen:
            tri = md["faces"][s]["tri6"]
            for row in cmap[tri[:, :3]]:
                f = fkey.get(tuple(sorted(row.tolist())))
                if f is None:
                    raise InputError(f"{what}: internal: a face triangle is not on the boundary", None)
                facets.append(f)
        return chosen, np.array(sorted(set(facets)))

    # Supports
    fixed = []
    supported_nodes = []
    sel_report = []
    for i, s in enumerate(req.get("supports", [])):
        what = f"supports[{i}]" + (f" ({s['label']})" if s.get("label") else "")
        faces, facets = select(s.get("at"), what)
        fix = s.get("fix", ["x", "y", "z"])
        if isinstance(fix, str):
            fix = list(fix)
        comps = []
        for c in fix:
            if c not in AXES:
                raise InputError(f"{what}: fix must list directions from x, y, z, got {fix}", "[\"x\", \"y\", \"z\"] holds it; [\"x\"] is a roller on a plane x = const")
            comps.append("xyz".index(c))
        fb = FacetBasis(mesh, ElementTetP2(), facets=facets, intorder=2)
        nodes = np.unique(fb.get_dofs(facets=facets).flatten())
        area = float(asm(LinearForm(lambda v, w: v), fb).sum())
        for c in comps:
            fixed.append(D[nodes, c])
        # A plane held only along its normal is a symmetry plane (a frictionless roller): it
        # makes no stress singularity, so a peak on it is not "at a support".
        at = s.get("at") or {}
        sym = s.get("symmetry", "plane" in at and comps == ["xyz".index(at["plane"])] if at.get("plane") in AXES else False)
        if not sym:
            supported_nodes.append(nodes)
        sel_report.append({"what": what, "faces": len(faces), "area": area, "fix": ["xyz"[c] for c in comps], "symmetry": bool(sym)})
    if not fixed:
        raise InputError("no supports", "hold the part somewhere: {\"at\": {\"plane\": \"x\", \"at\": 0}} clamps the face at x = 0")
    fixed = np.unique(np.concatenate(fixed))
    supported_nodes = np.unique(np.concatenate(supported_nodes)) if supported_nodes else np.zeros(0, np.int64)

    # Rigid motions the supports leave free.
    c0 = node_xyz.mean(0)
    R = rigid_modes(node_xyz - c0, D, ndof, scale)
    Rf = R[fixed]
    sv = np.linalg.svd(Rf, compute_uv=False) if len(fixed) >= 6 else np.zeros(6)
    if len(fixed) < 6 or sv.min() < 1e-8 * sv.max():
        _, s_, vt = np.linalg.svd(Rf if len(fixed) else np.zeros((1, 6)), full_matrices=True)
        s_full = np.zeros(6)
        s_full[: len(s_)] = s_
        names = ["moving along x", "moving along y", "moving along z", "turning about x", "turning about y", "turning about z"]
        free = [names[int(np.argmax(np.abs(vt[k])))] for k in range(6) if s_full[k] < 1e-8 * max(s_full.max(), 1e-300)]
        raise InputError(f"the supports leave the part free to move: {', '.join(sorted(set(free)))}", "add a support (or a direction to one) that stops that motion; a symmetry plane is a support fixing the direction normal to it")

    # Loads
    f = np.zeros(ndof)
    for i, ld in enumerate(req.get("loads", [])):
        what = f"loads[{i}]" + (f" ({ld['label']})" if ld.get("label") else "")
        faces, facets = select(ld.get("at"), what)
        fb = FacetBasis(mesh, ev, facets=facets, intorder=4)
        area = float(asm(LinearForm(lambda v, w: v[0]), fb).sum())
        kind = ld.get("kind")
        if kind == "pressure":
            pr = float(ld.get("p"))
            fl = asm(LinearForm(lambda v, w: -pr * dot(w.n, v)), fb)
        elif kind in ("force", "traction"):
            vec = point(ld.get("force") if kind == "force" else ld.get("t"), f"{what}.{'force' if kind == 'force' else 't'}")
            tr = vec / area if kind == "force" else vec
            fl = asm(LinearForm(lambda v, w: tr[0] * v[0] + tr[1] * v[1] + tr[2] * v[2]), fb)
        elif kind == "bearing":
            hole = ld.get("at", {}).get("hole")
            if hole is None:
                raise InputError(f"{what}: a bearing load acts on a hole", "at: {\"hole\": {\"center\": [x, y, z], \"axis\": \"z\", \"radius\": r}}")
            vec = point(ld.get("force"), f"{what}.force")
            mag = np.linalg.norm(vec)
            d = vec / mag if mag > 0 else vec
            cc = np.asarray(hole["center"], float)
            cc = np.append(cc, 0.0) if len(cc) == 2 else cc
            ax = axis_vec(hole.get("axis", "z"), f"{what} hole.axis")

            def shape(x):
                r = np.stack([x[k] - cc[k] for k in range(3)])
                r = r - np.einsum("k...,k->...", r, ax)[None] * ax.reshape(3, *([1] * (r.ndim - 1)))
                rn = np.sqrt(np.sum(r * r, axis=0))
                rn = np.where(rn > 0, rn, 1.0)
                u = r / rn
                c = np.maximum(np.einsum("k...,k->...", u, d), 0.0)
                return c * u

            unit = asm(LinearForm(lambda v, w: dot(shape(w.x), v)), fb)
            along = sum(unit[D[:, k]].sum() * d[k] for k in range(3))
            if along <= 0:
                raise InputError(f"{what}: the hole picked has no wall facing the load", None)
            fl = unit * (mag / along)
        else:
            raise InputError(f"{what}: kind '{kind}' is not known", "use pressure (p), force (total force vector, spread evenly over the faces), traction (t, force per area) or bearing (a pin pushing on a hole, force)")
        f += fl
        sel_report.append({"what": what, "faces": len(faces), "area": area, "kind": kind})
    applied = np.array([f[D[:, k]].sum() for k in range(3)])
    if not np.any(f):
        raise InputError("no loads", "add a load: {\"kind\": \"force\", \"at\": {...}, \"force\": [0, 0, -1000]}")

    # Solve: direct for small systems, smoothed-aggregation AMG + CG beyond.
    free = np.setdiff1d(np.arange(ndof), fixed)
    Kff = K[free][:, free].tocsr()
    ff = f[free]
    u = np.zeros(ndof)
    solver = "direct (SuperLU)"
    choice = req.get("solver", "auto")
    if choice not in ("auto", "direct", "amg"):
        raise InputError(f"solver '{choice}' is not known", "auto (direct up to 60 000 free dofs, AMG beyond), direct or amg")
    if choice == "direct" or (choice == "auto" and len(free) <= 60_000):
        u[free] = spsolve(Kff.tocsc(), ff)
    else:
        import pyamg
        B = R[free]
        # A small coarsest level solved sparse: a big one solved by the default dense
        # pseudo-inverse made each iteration cost seconds.
        # PyAMG estimates spectral radii from a start vector drawn from numpy's global generator:
        # seed it, or the answer moves in the 11th digit and a replay's files differ.
        np.random.seed(0)
        ml = pyamg.smoothed_aggregation_solver(Kff, B=B, symmetry="symmetric", strength=("symmetric", {"theta": 0.02}), max_coarse=500, max_levels=10, coarse_solver="splu")
        from scipy.sparse.linalg import cg
        it = [0]
        x, info = cg(Kff, ff, rtol=1e-11, maxiter=3000, M=ml.aspreconditioner(cycle="V"), callback=lambda xk: it.__setitem__(0, it[0] + 1))
        if info != 0:
            raise InputError(f"the iterative solver did not converge ({it[0]} iterations)", "the part may be barely held (a support that almost lets it move); check the supports, or try a coarser mesh_size")
        u[free] = x
        solver = f"smoothed-aggregation AMG + CG ({it[0]} iterations)"
    log(f"solved, {solver}")
    residual = float(np.linalg.norm(Kff @ u[free] - ff) / max(np.linalg.norm(ff), 1e-300))
    rf = K @ u - f
    reactions = np.array([rf[np.intersect1d(D[:, k], fixed)].sum() for k in range(3)])
    eq = float(np.linalg.norm(applied + reactions) / max(np.linalg.norm(applied), 1e-300))

    # Stresses at every element node, averaged at the nodes.
    X = ElementTetP2().doflocs.T  # reference coordinates of the 10 nodes
    qb = Basis(mesh, ev, quadrature=(X, np.ones(X.shape[1]) / X.shape[1]))
    G = qb.interpolate(u).grad  # (3, 3, nelem, 10)
    eps = 0.5 * (G + np.transpose(G, (1, 0, 2, 3)))
    tr = eps[0, 0] + eps[1, 1] + eps[2, 2]
    S = 2 * mu * eps
    for k in range(3):
        S[k, k] += lam * tr
    comp = np.stack([S[0, 0], S[1, 1], S[2, 2], S[1, 2], S[0, 2], S[0, 1]])  # (6, nelem, 10)
    edofs = sb.element_dofs  # (10, nelem): scalar node of each local node
    acc = np.zeros((6, nn))
    cnt = np.zeros(nn)
    for k in range(10):
        np.add.at(acc.T, edofs[k], comp[:, :, k].T)
        np.add.at(cnt, edofs[k], 1.0)
    stress = (acc / np.maximum(cnt, 1)).T  # (nn, 6): sxx syy szz syz sxz sxy
    sx, sy, sz, syz, sxz, sxy = stress.T
    vm = np.sqrt(0.5 * ((sx - sy) ** 2 + (sy - sz) ** 2 + (sz - sx) ** 2) + 3 * (syz**2 + sxz**2 + sxy**2))
    disp = u[D]  # (nn, 3)

    # Peak away from supports: farther than NEAR_SUPPORT element sizes from any supported node.
    if len(supported_nodes):
        dist, _ = cKDTree(node_xyz[supported_nodes]).query(node_xyz)
    else:  # symmetry planes only
        dist = np.full(len(node_xyz), np.inf)
    away = dist > NEAR_SUPPORT * h
    i_pk = int(np.argmax(vm))
    i_free = int(np.argmax(np.where(away, vm, -np.inf))) if away.any() else None
    dm = np.linalg.norm(disp, axis=1)
    i_d = int(np.argmax(dm))

    # Element size near each node: mean edge length of the tets around it (corner edges).
    q = md["quality"]
    return {
        "mesh": mesh, "pverts": p, "md": md, "node_xyz": node_xyz, "disp": disp, "stress": stress, "vm": vm, "away": away,
        "supported_nodes": supported_nodes, "applied": applied, "reactions": reactions, "eq": eq, "residual": residual,
        "solver": solver, "i_pk": i_pk, "i_free": i_free, "i_d": i_d, "dm": dm, "ndof": ndof, "nfree": len(free),
        "selections": sel_report, "quality": q, "edofs": edofs, "time": time.time() - t0, "sb": sb,
    }


def probe(r, a):
    """Displacement and (node-averaged) stress at point `a`, interpolated with the element's
    quadratic shape functions; the tet holding the point is found on the straight-sided mesh of
    the corner nodes. A point outside it (off a curved face by the facet sag) takes the nearest
    node, and says so."""
    xyz, p, t = r["node_xyz"], r["pverts"], r["mesh"].t[:4]
    pa = p[:, t[0]].T
    J = np.stack([p[:, t[1]].T - pa, p[:, t[2]].T - pa, p[:, t[3]].T - pa], axis=2)  # (ne, 3, 3)
    # Candidate elements: those whose corner box holds the point.
    lo, hi = p[:, t].min(axis=1).T, p[:, t].max(axis=1).T
    tol = 1e-9 * (np.ptp(p, axis=1).max())
    cand = np.where(np.all((a >= lo - tol) & (a <= hi + tol), axis=1))[0]
    for e in cand:
        try:
            l123 = np.linalg.solve(J[e], a - pa[e])
        except np.linalg.LinAlgError:
            continue
        lam = np.array([1 - l123.sum(), *l123])
        if lam.min() >= -1e-9:
            # skfem's P2 tet: corners 0-3, then edges (0,1), (1,2), (0,2), (0,3), (1,3), (2,3)
            ed = [(0, 1), (1, 2), (0, 2), (0, 3), (1, 3), (2, 3)]
            N = np.concatenate([lam * (2 * lam - 1), [4 * lam[i] * lam[j] for i, j in ed]])
            nodes = r["edofs"][:, e]
            d = N @ r["disp"][nodes]
            s = N @ r["stress"][nodes]
            sx, sy, sz, syz, sxz, sxy = s
            v = math.sqrt(max(0.5 * ((sx - sy) ** 2 + (sy - sz) ** 2 + (sz - sx) ** 2) + 3 * (syz**2 + sxz**2 + sxy**2), 0.0))
            return {"at": a.tolist(), "inside": True, "displacement": d.tolist(), "stress": s.tolist(), "von_mises": v}
    i = int(np.argmin(np.linalg.norm(xyz - a, axis=1)))
    return {"at": a.tolist(), "inside": False, "node": xyz[i].tolist(), "displacement": r["disp"][i].tolist(), "stress": r["stress"][i].tolist(), "von_mises": float(r["vm"][i])}


def rigid_modes(x, D, ndof, scale):
    """The six rigid-body motions as dof vectors (rotations scaled by the part's size)."""
    R = np.zeros((ndof, 6))
    L = max(scale, 1e-300)
    for k in range(3):
        R[D[:, k], k] = 1.0
    # rotation about x: (0, -z, y); about y: (z, 0, -x); about z: (-y, x, 0)
    R[D[:, 1], 3], R[D[:, 2], 3] = -x[:, 2] / L, x[:, 1] / L
    R[D[:, 2], 4], R[D[:, 0], 4] = -x[:, 0] / L, x[:, 2] / L
    R[D[:, 0], 5], R[D[:, 1], 5] = -x[:, 1] / L, x[:, 0] / L
    return R


def size_at(r, at):
    """Mean edge length of the elements around the corner node nearest `at`."""
    mesh = r["mesh"]
    p = r["pverts"]
    i = int(np.argmin(np.sum((p.T - at) ** 2, axis=1)))
    els = np.where(np.any(mesh.t[:4] == i, axis=0))[0]
    if len(els) == 0:
        return 0.0
    tt = mesh.t[:4, els]
    pairs = [(0, 1), (1, 2), (0, 2), (0, 3), (1, 3), (2, 3)]
    lens = [np.linalg.norm(p[:, tt[a]] - p[:, tt[b]], axis=0) for a, b in pairs]
    return float(np.mean(lens))


def peak_near(r, at, radius, away_only):
    d = np.linalg.norm(r["node_xyz"] - at, axis=1)
    ok = d <= radius
    if away_only:
        ok &= r["away"]
    return float(r["vm"][ok].max()) if ok.any() else 0.0


def growth_slope(sizes, values):
    pts = [(-math.log(h), math.log(v)) for h, v in zip(sizes, values) if h > 0 and v > 0]
    if len(pts) < 2:
        return 0.0
    mx = sum(a for a, _ in pts) / len(pts)
    my = sum(b for _, b in pts) / len(pts)
    sxx = sum((a - mx) ** 2 for a, _ in pts)
    sxy = sum((a - mx) * (b - my) for a, b in pts)
    return sxy / sxx if sxx > 0 else 0.0


def classify(label, at, sizes, values):
    """fea2d's classify (crates/fea/src/convergence.rs), unchanged."""
    if len(values) >= 3:
        s0, s1, s2 = values[-3:]
    elif len(values) == 2:
        s0, s1, s2 = values[0], values[0], values[1]
    else:
        return {"label": label, "at": at, "sizes": sizes, "values": values, "change": 0.0, "ratio": None, "slope": 0.0, "extrapolated": None, "status": "notChecked"}
    d1, d2 = s1 - s0, s2 - s1
    change = abs(d2) / abs(s2) if abs(s2) > 0 else 0.0
    ratio = d2 / d1 if abs(d1) > 2.2e-16 * max(abs(s2), 1.0) else None
    slope = growth_slope(sizes, values)
    first = values[0]
    if len(values) >= 3 and slope >= SINGULAR_SLOPE and s2 > first and d2 > 0 and change > TOLERANCE / 2:
        status = "singular"
    elif change <= TOLERANCE:
        status = "converged"
    else:
        status = "notConverged"
    extra = s2 + d2 * ratio / (1 - ratio) if (ratio is not None and 0 < ratio < SHRINKING and status == "notConverged") else None
    return {"label": label, "at": at, "sizes": sizes, "values": values, "change": change, "ratio": ratio, "slope": slope, "extrapolated": extra, "status": status}


def place(at):
    return "(" + ", ".join(f"{v:.4f}" for v in at) + ")"


def verdict(points):
    """fea2d's verdict: which peak governs and one sentence on why."""
    overall_singular = bool(points) and points[0]["status"] == "singular"
    gi = 1 if overall_singular and len(points) > 1 else 0
    if not points:
        return {"status": "notChecked", "reason": "no peak to check", "points": [], "governing": None}
    g = points[gi]
    at, pct = place(g["at"]), g["change"] * 100
    st = g["status"]
    if st == "converged" and overall_singular:
        reason = f"the peak away from supports at {at} changed {pct:.2f}% on the last refinement; the overall peak at a support is singular (a rigid restraint), so it is not judged"
    elif st == "converged":
        reason = f"the peak at {at} changed {pct:.2f}% on the last refinement (under {TOLERANCE * 100:.0f}%)"
    elif st == "notConverged":
        x = g["extrapolated"]
        reason = f"the peak at {at} still changed {pct:.1f}% on the last refinement" + (f"; it is heading for about {x:.4f}" if x is not None else "") + ": refine the mesh there (a smaller mesh_size)"
    elif st == "singular":
        reason = f"the peak at {at} grows each time the mesh is refined (a sharp corner or a rigid edge): it has no converged value; model the real fillet or attachment there"
    else:
        reason = f"the peak at {at} could not be followed"
    return {"status": st, "reason": reason, "points": points, "governing": gi}


def convergence(gmsh, req, step_path, h, base):
    if len(base["node_xyz"]) > MAX_NODES_CHECK:
        return {"status": "notChecked", "reason": f"the mesh has more than {MAX_NODES_CHECK} nodes; refine it locally and compare by hand", "points": [], "governing": None}
    xyz = base["node_xyz"]
    targets = [("overall peak", xyz[base["i_pk"]], False)]
    if base["i_free"] is not None and np.linalg.norm(xyz[base["i_free"]] - xyz[base["i_pk"]]) > READ_RADIUS * h:
        targets.append(("peak away from supports", xyz[base["i_free"]], True))
    read = READ_RADIUS * h
    points = []
    for label, at, away in targets:
        h0 = max(min(h, size_at(base, at)), 1e-300)
        sizes, values = [size_at(base, at)], [peak_near(base, at, read, away)]
        for lv in LEVELS:
            r = solve(gmsh, req, step_path, h, balls=[(at, WINDOW * h0, h0 * lv)])
            sizes.append(size_at(r, at))
            values.append(peak_near(r, at, read, away))
        p = classify(label, at.tolist(), sizes, values)
        points.append(p)
    return verdict(points)


# ---------------------------------------------------------------------------------------------
# Scene

def write_scene(r, name, unit, path):
    from bench_scene import Scene, band_color

    mesh, sb = r["mesh"], r["sb"]
    vm, xyz = r["vm"], r["node_xyz"]
    lo, hi = float(vm.min()), float(vm.max())
    span = max(hi - lo, 1e-300)
    bands = 12
    col = np.array([band_color((v - lo) / span, bands) for v in vm], np.uint8)
    bf = mesh.boundary_facets()
    fv = mesh.facets[:, bf]  # corner vertices (scalar node = vertex index for corners)
    fe = mesh.f2e[:, bf]  # edges (0-1, 1-2, 0-2 of the facet's sorted vertices)
    vnode = sb.nodal_dofs[0]
    enode = sb.edge_dofs[0]
    a, b, c = vnode[fv[0]], vnode[fv[1]], vnode[fv[2]]
    # Match each facet edge to its corners: an edge's node is the one between its two vertices.
    medges = mesh.edges
    def mid_of(e, u, v):
        return enode[e]
    eab, ebc, eac = [], [], []
    for k in range(3):
        ek = fe[k]
        ends = np.sort(medges[:, ek], axis=0)
        eab.append((ends[0] == np.minimum(fv[0], fv[1])) & (ends[1] == np.maximum(fv[0], fv[1])))
        ebc.append((ends[0] == np.minimum(fv[1], fv[2])) & (ends[1] == np.maximum(fv[1], fv[2])))
        eac.append((ends[0] == np.minimum(fv[0], fv[2])) & (ends[1] == np.maximum(fv[0], fv[2])))
    pick = lambda masks: enode[np.select(masks, [fe[0], fe[1], fe[2]])]
    mab, mbc, mac = pick(eab), pick(ebc), pick(eac)
    # Outward: away from the element's centroid.
    el = mesh.f2t[0, bf]
    cen = mesh.p[:, mesh.t[:, el]].mean(axis=1).T
    tris = []
    for t3 in ((a, mab, mac), (mab, b, mbc), (mac, mbc, c), (mab, mbc, mac)):
        tris.append(np.stack(t3, 1))
    T = np.concatenate(tris)
    C = np.tile(cen, (4, 1))
    P0, P1, P2 = xyz[T[:, 0]], xyz[T[:, 1]], xyz[T[:, 2]]
    nrm = np.cross(P1 - P0, P2 - P0)
    flip = np.einsum("ij,ij->i", nrm, (P0 + P1 + P2) / 3 - C) < 0
    T[flip] = T[flip][:, [0, 2, 1]]
    nrm[flip] *= -1
    nrm /= np.maximum(np.linalg.norm(nrm, axis=1, keepdims=True), 1e-300)
    pos_ = xyz[T].reshape(-1, 3)
    nor = np.repeat(nrm, 3, axis=0)
    cols = col[T].reshape(-1, 3)
    sc = Scene(name, unit)
    sc.mesh("part", pos_, nor, cols, np.arange(len(pos_)))
    ed = r["md"]["edges"]
    if len(ed):
        # edges come in gmsh node numbering; find our nodes by position
        from scipy.spatial import cKDTree
        tree = cKDTree(xyz)
        gx = r["md"]["coords"]
        _, ia = tree.query(gx[ed[:, 0]])
        _, ib = tree.query(gx[ed[:, 1]])
        _, im = tree.query(gx[ed[:, 2]])
        seg = np.stack([xyz[ia], xyz[im], xyz[im], xyz[ib]], 1).reshape(-1, 3)
        sc.line_set("outline", seg)
    sc.legend = {"title": "von Mises stress", "unit": unit, "min": lo, "max": hi, "bands": bands}
    open(path, "wb").write(sc.to_glb())
    bmin, bmax = sc.bounds()
    return {"file": "scene.glb", "triangles": sc.triangles(), "bounds_min": bmin, "bounds_max": bmax, "legend_min": lo, "legend_max": hi}


# ---------------------------------------------------------------------------------------------

def main():
    req = json.load(open("request.json"))["inputs"]
    step_path = req.get("step")
    if "part" not in req:
        fail("no part", "part: {\"kind\": \"box\", \"size\": [100, 10, 10]} (box, cylinder, tube, extrude or step)")
    if "material" not in req or not isinstance(req["material"], dict):
        fail("no material", "material: {\"E\": 210000, \"nu\": 0.3, \"yield\": 235} in the units of the model (mm, N, MPa)")
    try:
        h = pos(req.get("mesh_size"), "mesh_size")
    except InputError as e:
        fail(e.error, "mesh_size is the largest element edge, in model units; about a third of the thinnest wall is a start")
    unit = str(req.get("stress_unit", "MPa"))

    import gmsh
    gmsh.initialize(["-noenv"], readConfigFiles=False)
    gmsh.option.setNumber("General.Terminal", 0)
    gmsh.option.setNumber("General.NumThreads", 1)
    gmsh.option.setNumber("Mesh.MaxNumThreads3D", 1)
    try:
        base = solve(gmsh, req, step_path, h)
        if req.get("convergence", True):
            conv = convergence(gmsh, req, step_path, h, base)
        else:
            conv = {"status": "notChecked", "reason": "the convergence check was turned off", "points": [], "governing": None}
        # Back to the solved mesh for the part's STEP (the check rebuilt the model).
        gmsh.clear()
        gmsh.model.add("part")
        build_part(gmsh, req["part"], step_path)
        gmsh.model.occ.synchronize()
        gmsh.write("out/part.step")
        # The STEP header carries the time of writing: pin it so a replay gives the same bytes.
        import re
        txt = open("out/part.step").read()
        txt = re.sub(r"FILE_NAME\('([^']*)','[^']*'", r"FILE_NAME('\1','2000-01-01T00:00:00'", txt, count=1)
        open("out/part.step", "w").write(txt)
    except InputError as e:
        gmsh.finalize()
        fail(e.error, e.hint)
    except Exception as e:  # gmsh errors, solver failures
        import traceback
        traceback.print_exc()
        gmsh.finalize()
        fail(f"{type(e).__name__}: {e}", "check the part is a valid solid, the mesh_size is sensible for its size, and the supports hold it")
    gmsh.finalize()

    xyz, vm, disp, stress = base["node_xyz"], base["vm"], base["disp"], base["stress"]
    warnings = []
    near_pk = not base["away"][base["i_pk"]]
    pts = conv.get("points") or []
    # Symmetry planes are not supports here (see solve), so a peak "at a support" is at a held
    # face: rigid, an idealisation even when the check calls it converged.
    if near_pk:
        warnings.append(f"the overall peak ({vm[base['i_pk']]:.4f}) sits at a held face: a rigid restraint is an idealisation there (no bolt, no clearance, no contact), singular at sharp edges and doubtful even when the check calls it converged. Read the peak away from supports (summary.peak_away_finest) unless the real attachment is modelled")
    if conv["status"] in ("singular", "notConverged"):
        warnings.append(f"mesh: {conv['reason']}")
    g = conv["points"][conv["governing"]] if conv.get("governing") is not None else None
    governing_value = g["values"][-1] if g else (float(vm[base["i_free"]]) if (near_pk and base["i_free"] is not None) else float(vm[base["i_pk"]]))
    # The peak away from supports on the finest mesh the check reached (else the first mesh).
    gp = [p_ for p_ in pts if p_["label"] == "peak away from supports"]
    away_value = gp[0]["values"][-1] if gp else (float(vm[base["i_free"]]) if base["i_free"] is not None else None)
    if gp:
        away_status = gp[0]["status"]
    elif pts and not near_pk:
        away_status = pts[0]["status"]  # the overall peak is itself away from supports
        away_value = pts[0]["values"][-1]
    else:
        away_status = "notChecked"
    y = req["material"].get("yield")
    sf = None
    if y is not None and governing_value > 0 and conv["status"] != "singular":
        sf = float(y) / governing_value
    if base["eq"] > 1e-6:
        warnings.append(f"equilibrium: the reactions miss the applied load by {base['eq']:.2e} of it")
    if base["residual"] > 1e-6:
        warnings.append(f"solver: relative residual {base['residual']:.2e}")
    q = base["quality"]
    if q.min() < 0.1:
        warnings.append(f"mesh quality: the worst element has quality {q.min():.3f} (gmsh minSICN, 1 is a regular tetrahedron); stresses there are less reliable")

    probes = []
    for k, pt in enumerate(req.get("probes", [])):
        try:
            a = point(pt, f"probes[{k}]")
        except InputError as e:
            fail(e.error, "a probe is a point [x, y, z]; it returns the displacement and stress there")
        probes.append(probe(base, a))

    scene = write_scene(base, req.get("name", "part"), unit, "out/scene.glb")
    scene["legend_max_is_reported_peak"] = bool(abs(scene["legend_max"] - vm[base["i_pk"]]) <= 1e-9 * max(abs(vm[base["i_pk"]]), 1e-300))

    with open("out/nodes.csv", "w") as fh:
        fh.write("x,y,z,ux,uy,uz,sxx,syy,szz,syz,sxz,sxy,von_mises\n")
        for i in range(len(xyz)):
            fh.write(",".join(f"{v:.9g}" for v in (*xyz[i], *disp[i], *stress[i], vm[i])) + "\n")

    i_free = base["i_free"]
    summary = {
        "peak_von_mises": float(vm[base["i_pk"]]),
        "peak_von_mises_at": xyz[base["i_pk"]].tolist(),
        "peak_von_mises_at_support": bool(near_pk),
        "peak_von_mises_free": float(vm[i_free]) if i_free is not None else None,
        "peak_von_mises_free_at": xyz[i_free].tolist() if i_free is not None else None,
        "governing_peak": governing_value,
        "peak_away_finest": away_value,
        "peak_away_status": away_status,
        "safety_factor_away": (float(y) / away_value) if (y is not None and away_value and away_status != "singular") else None,
        "governing": g["label"] if g else ("peak away from supports" if near_pk else "overall peak"),
        "safety_factor": sf,
        "max_displacement": float(base["dm"][base["i_d"]]),
        "max_displacement_at": xyz[base["i_d"]].tolist(),
        "max_displacement_vector": disp[base["i_d"]].tolist(),
        "applied": base["applied"].tolist(),
        "reactions": base["reactions"].tolist(),
        "equilibrium_error": base["eq"],
        "residual": base["residual"],
        "solver": base["solver"],
        "bbox_min": base["md"]["bbox"][0].tolist(),
        "bbox_max": base["md"]["bbox"][1].tolist(),
        "mesh_size": h,
        "elements": int(base["mesh"].t.shape[1]),
        "nodes": int(len(xyz)),
        "dofs": int(base["ndof"]),
        "quality_min": float(q.min()),
        "quality_mean": float(q.mean()),
        "quality_below_0_2": int((q < 0.2).sum()),
    }
    with open("out/results.csv", "w") as fh:
        fh.write("reading,value,unit,x,y,z\n")
        rows = [("peak von Mises", summary["peak_von_mises"], unit, summary["peak_von_mises_at"]),
                ("peak von Mises away from supports", summary["peak_von_mises_free"], unit, summary["peak_von_mises_free_at"]),
                ("governing peak (finest mesh)", governing_value, unit, g["at"] if g else None),
                ("safety factor", sf, "", None),
                ("max displacement", summary["max_displacement"], "model length", summary["max_displacement_at"]),
                ("applied x", summary["applied"][0], "force", None), ("applied y", summary["applied"][1], "force", None), ("applied z", summary["applied"][2], "force", None),
                ("reaction x", summary["reactions"][0], "force", None), ("reaction y", summary["reactions"][1], "force", None), ("reaction z", summary["reactions"][2], "force", None),
                ("equilibrium error", summary["equilibrium_error"], "", None), ("elements", summary["elements"], "", None), ("nodes", summary["nodes"], "", None),
                ("worst element quality (minSICN)", summary["quality_min"], "", None)]
        for p_ in (conv.get("points") or []):
            for k, (s_, v_) in enumerate(zip(p_["sizes"], p_["values"])):
                rows.append((f"convergence {p_['label']} level {k} (element size {s_:.4g})", v_, unit, p_["at"]))
        for name, v, un, at in rows:
            at = at if at is not None else ["", "", ""]
            fh.write(f"{name},{'' if v is None else f'{v:.9g}'},{un}," + ",".join(str(a) if a == "" else f"{a:.6g}" for a in at) + "\n")

    values = {"summary": summary, "convergence": conv, "warnings": warnings, "probes": probes, "scene": scene,
              "selections": base["selections"], "stress_components": "[sxx, syy, szz, syz, sxz, sxy]", "files": ["scene.glb", "nodes.csv", "results.csv", "part.step"]}
    json.dump({"values": clean(values)}, open("result.json", "w"))


if __name__ == "__main__":
    main()
