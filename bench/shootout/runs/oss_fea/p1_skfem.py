import json
import numpy as np
from skfem import (
    BilinearForm,
    Basis,
    ElementTriP1,
    ElementTriP2,
    ElementVector,
    FacetBasis,
    LinearForm,
    MeshTri,
    condense,
    solve,
)
from skfem.helpers import d, sym_grad


def main() -> None:
    E = 200000.0  # MPa
    nu = 0.30
    P = 100.0  # MPa
    lam = E * nu / ((1.0 + nu) * (1.0 - 2.0 * nu))
    mu = E / (2.0 * (1.0 + nu))

    # Match fea2d ~1.25 mm nominal spacing on r in [50, 100], z in [0, 20]
    mesh = MeshTri.init_tensor(
        np.linspace(50.0, 100.0, 41),
        np.linspace(0.0, 20.0, 17),
    ).with_boundaries(
        {
            "inner": lambda x: np.isclose(x[0], 50.0),
            "bottom": lambda x: np.isclose(x[1], 0.0),
        }
    )

    elem = ElementVector(ElementTriP2())
    basis = Basis(mesh, elem, intorder=4)

    @BilinearForm
    def a(u, v, w):
        r = w.x[0]
        eu = sym_grad(u)
        ev = sym_grad(v)
        et_u = u[0] / r
        et_v = v[0] / r
        tr_u = eu[0, 0] + eu[1, 1] + et_u
        tr_v = ev[0, 0] + ev[1, 1] + et_v
        inner_e = (
            eu[0, 0] * ev[0, 0]
            + eu[1, 1] * ev[1, 1]
            + et_u * et_v
            + 2.0 * eu[0, 1] * ev[0, 1]
        )
        return (2.0 * mu * inner_e + lam * tr_u * tr_v) * r

    fb_inner = FacetBasis(mesh, elem, facets=mesh.boundaries["inner"])

    @LinearForm
    def load_inner(v, w):
        return P * v[0] * w.x[0]

    K = a.assemble(basis)
    f = load_inner.assemble(fb_inner)

    dofs_z0 = basis.get_dofs("bottom").all(["u^2"])
    u = solve(*condense(K, f, D=dofs_z0))

    # L2 projection of stress components onto P2 scalar space for point sampling
    sbasis = Basis(mesh, ElementTriP2(), intorder=4)
    M = BilinearForm(lambda p, q, w: p * q).assemble(sbasis)

    uh = basis.interpolate(u)

    def project_stress(expr):
        rhs = LinearForm(lambda q, w: expr(uh, w) * q).assemble(sbasis)
        return solve(M, rhs)

    def sr_fn(val, w):
        eu = sym_grad(val)
        tr = eu[0, 0] + eu[1, 1] + val[0] / w.x[0]
        return 2.0 * mu * eu[0, 0] + lam * tr

    def st_fn(val, w):
        eu = sym_grad(val)
        tr = eu[0, 0] + eu[1, 1] + val[0] / w.x[0]
        return 2.0 * mu * (val[0] / w.x[0]) + lam * tr

    def sz_fn(val, w):
        eu = sym_grad(val)
        tr = eu[0, 0] + eu[1, 1] + val[0] / w.x[0]
        return 2.0 * mu * eu[1, 1] + lam * tr

    def trz_fn(val, w):
        eu = sym_grad(val)
        return 2.0 * mu * eu[0, 1]

    sr_vec = project_stress(sr_fn)
    st_vec = project_stress(st_fn)
    sz_vec = project_stress(sz_fn)
    trz_vec = project_stress(trz_fn)

    pts = np.array([[50.0, 75.0, 100.0], [10.0, 10.0, 10.0]])
    sr = sbasis.probes(pts) @ sr_vec
    st = sbasis.probes(pts) @ st_vec
    sz = sbasis.probes(pts) @ sz_vec
    trz = sbasis.probes(pts) @ trz_vec

    # Radial displacement u_r = u[0] sampled on P2 scalar space
    ur_p2 = u[0::2]
    ur_pts = sbasis.probes(np.array([[50.0, 100.0], [10.0, 10.0]])) @ ur_p2

    s_r0, s_t0, s_z0, tau0 = float(sr[0]), float(st[0]), float(sz[0]), float(trz[0])
    vm_bore = float(
        np.sqrt(
            0.5
            * (
                (s_r0 - s_t0) ** 2
                + (s_t0 - s_z0) ** 2
                + (s_z0 - s_r0) ** 2
                + 6.0 * tau0**2
            )
        )
    )

    out = {
        "bore_hoop_stress_MPa": s_t0,
        "bore_radial_stress_MPa": s_r0,
        "bore_von_mises_MPa": vm_bore,
        "mid_hoop_stress_MPa": float(st[1]),
        "bore_radial_disp_mm": float(ur_pts[0]),
        "outer_radial_disp_mm": float(ur_pts[1]),
    }
    print(json.dumps(out))


if __name__ == "__main__":
    main()
