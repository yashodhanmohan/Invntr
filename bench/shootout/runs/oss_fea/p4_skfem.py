import json
import math
import numpy as np
from skfem import (
    BilinearForm,
    Basis,
    ElementTriP2,
    ElementVector,
    FacetBasis,
    LinearForm,
    MeshTri,
    condense,
    solve,
)
from skfem.helpers import sym_grad


def build_plate_hole_mesh(nu_half: int = 32, nv: int = 28) -> MeshTri:
    # Parametric grid in [0, 1]^2 mapped smoothly to quarter domain [0..80] x [0..30] minus hole r=6
    u_grid = np.linspace(0.0, 1.0, 2 * nu_half + 1)
    v_grid = np.linspace(0.0, 1.0, nv + 1)
    base = MeshTri.init_tensor(u_grid, v_grid)

    alpha = math.atan2(30.0, 80.0)
    R = 6.0
    uu = base.p[0]
    vv = base.p[1]

    # Radial grading concentrating elements near the circular hole
    k_grade = 2.6
    w = (np.exp(k_grade * vv) - 1.0) / (math.exp(k_grade) - 1.0)

    theta = np.where(
        uu <= 0.5,
        alpha * (uu / 0.5),
        alpha + (0.5 * math.pi - alpha) * ((uu - 0.5) / 0.5),
    )
    x_in = R * np.cos(theta)
    y_in = R * np.sin(theta)

    x_out = np.where(uu <= 0.5, 80.0, 80.0 * (1.0 - (uu - 0.5) / 0.5))
    y_out = np.where(uu <= 0.5, 30.0 * (uu / 0.5), 30.0)

    px = (1.0 - w) * x_in + w * x_out
    py = (1.0 - w) * y_in + w * y_out
    # Enforce exact boundary coordinates against floating-point drift
    px = np.where(np.isclose(uu, 1.0), 0.0, px)
    py = np.where(np.isclose(uu, 0.0), 0.0, py)

    return MeshTri(np.vstack([px, py]), base.t).with_boundaries(
        {
            "sym_bottom": lambda x: np.isclose(x[1], 0.0, atol=1e-9),
            "sym_left": lambda x: np.isclose(x[0], 0.0, atol=1e-9),
            "load_right": lambda x: np.isclose(x[0], 80.0, atol=1e-9),
        }
    )


def main() -> None:
    E = 200000.0  # MPa
    nu = 0.30
    sigma0 = 50.0  # MPa
    # Plane stress Lame constants
    lam_ps = E * nu / (1.0 - nu**2)
    mu = E / (2.0 * (1.0 + nu))

    mesh = build_plate_hole_mesh()
    elem = ElementVector(ElementTriP2())
    basis = Basis(mesh, elem, intorder=4)

    @BilinearForm
    def a(u, v, w):
        eu = sym_grad(u)
        ev = sym_grad(v)
        tr_u = eu[0, 0] + eu[1, 1]
        tr_v = ev[0, 0] + ev[1, 1]
        inner_e = eu[0, 0] * ev[0, 0] + eu[1, 1] * ev[1, 1] + 2.0 * eu[0, 1] * ev[0, 1]
        return 2.0 * mu * inner_e + lam_ps * tr_u * tr_v

    fb_right = FacetBasis(mesh, elem, facets=mesh.boundaries["load_right"])

    @LinearForm
    def load_right(v, w):
        return sigma0 * v[0]

    K = a.assemble(basis)
    f = load_right.assemble(fb_right)

    D = np.concatenate(
        [
            basis.get_dofs("sym_bottom").all(["u^2"]),
            basis.get_dofs("sym_left").all(["u^1"]),
        ]
    )
    u = solve(*condense(K, f, D=D))

    # L2 projection of sigma_xx onto scalar P2 space (piecewise linear strain -> P1/P2 smooth recovery)
    sbasis = Basis(mesh, ElementTriP2(), intorder=4)
    M = BilinearForm(lambda p, q, w: p * q).assemble(sbasis)
    uh = basis.interpolate(u)

    def sx_fn(val, w):
        eu = sym_grad(val)
        return 2.0 * mu * eu[0, 0] + lam_ps * (eu[0, 0] + eu[1, 1])

    sx_vec = solve(M, LinearForm(lambda q, w: sx_fn(uh, w) * q).assemble(sbasis))
    # Nudge slightly inside domain by 1e-6 if needed for exact boundary point search
    pts = np.array([[1e-6, 1e-6], [6.0 + 1e-6, 30.0 - 1e-6]])
    sx_vals = sbasis.probes(pts) @ sx_vec

    max_sx = float(sx_vals[0])
    out = {
        "max_sigma_x_MPa": max_sx,
        "stress_concentration_kt_gross": max_sx / sigma0,
        "net_section_nom_MPa": sigma0 / (1.0 - 12.0 / 60.0),
        "outer_edge_sigma_x_MPa": float(sx_vals[1]),
    }
    print(json.dumps(out))


if __name__ == "__main__":
    main()
