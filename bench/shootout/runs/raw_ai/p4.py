import json
import math
import numpy as np
import scipy.sparse
import scipy.sparse.linalg


def lag1d(t):
    return np.array([0.5 * t * (t - 1.0), 1.0 - t * t, 0.5 * t * (t + 1.0)], dtype=float)


def dlag1d(t):
    return np.array([t - 0.5, -2.0 * t, t + 0.5], dtype=float)


def main():
    E = 200000.0  # MPa
    nu = 0.30
    t = 5.0  # mm
    L_half = 80.0  # mm
    H_half = 30.0  # mm
    W = 2.0 * H_half  # 60.0 mm
    R = 6.0  # mm
    sigma_0 = 50.0  # MPa

    # 3-block structured Q9 mesh on quarter domain [0, 80] x [0, 30] \ hole(R=6)
    n_u = 24
    n_v = 16
    n_x = 20

    nu_nodes = 2 * n_u + 1
    nv_nodes = 4 * n_v + 1
    nx_nodes = 2 * n_x + 1
    ny_nodes = 2 * n_v + 1

    def id12(iu, jv):
        return iu * nv_nodes + jv

    def id3(ix, jy):
        if ix == 0:
            return id12(2 * n_u, jy)
        return nu_nodes * nv_nodes + (ix - 1) * ny_nodes + jy

    n_nodes = nu_nodes * nv_nodes + 2 * n_x * ny_nodes
    coords = np.zeros((n_nodes, 2), dtype=float)

    for iu in range(nu_nodes):
        u_lin = iu / (2.0 * n_u)
        s = u_lin ** 1.8
        for jv in range(nv_nodes):
            tv = jv / (2.0 * n_v)
            theta = (math.pi / 4.0) * tv
            if jv == 0:
                x_in, y_in, x_out, y_out = R, 0.0, H_half, 0.0
            elif jv == 2 * n_v:
                c = math.cos(math.pi / 4.0)
                x_in, y_in, x_out, y_out = R * c, R * c, H_half, H_half
            elif jv == 4 * n_v:
                x_in, y_in, x_out, y_out = 0.0, R, 0.0, H_half
            elif jv < 2 * n_v:
                x_in, y_in = R * math.cos(theta), R * math.sin(theta)
                x_out, y_out = H_half, H_half * math.tan(theta)
            else:
                x_in, y_in = R * math.cos(theta), R * math.sin(theta)
                x_out, y_out = H_half / math.tan(theta), H_half
            coords[id12(iu, jv), 0] = (1.0 - s) * x_in + s * x_out
            coords[id12(iu, jv), 1] = (1.0 - s) * y_in + s * y_out

    for ix in range(1, nx_nodes):
        x = H_half + (L_half - H_half) * (ix / (2.0 * n_x))
        for jy in range(ny_nodes):
            if jy == 0:
                y = 0.0
            elif jy == 2 * n_v:
                y = H_half
            else:
                y = H_half * math.tan((math.pi / 4.0) * (jy / (2.0 * n_v)))
            coords[id3(ix, jy), 0] = x
            coords[id3(ix, jy), 1] = y

    elem_list = []
    for eu in range(n_u):
        for ev in range(2 * n_v):
            elem_list.append(
                [id12(2 * eu + a, 2 * ev + b) for a in (0, 1, 2) for b in (0, 1, 2)]
            )
    for ex in range(n_x):
        for ey in range(n_v):
            elem_list.append(
                [id3(2 * ex + a, 2 * ey + b) for a in (0, 1, 2) for b in (0, 1, 2)]
            )
    elems = np.array(elem_list, dtype=int)
    nelem = elems.shape[0]
    ndof = 2 * n_nodes

    # Plane stress constitutive matrix
    D = (E / (1.0 - nu ** 2)) * np.array(
        [
            [1.0, nu, 0.0],
            [nu, 1.0, 0.0],
            [0.0, 0.0, 0.5 * (1.0 - nu)],
        ],
        dtype=float,
    )

    gp = [-math.sqrt(3.0 / 5.0), 0.0, math.sqrt(3.0 / 5.0)]
    gw = [5.0 / 9.0, 8.0 / 9.0, 5.0 / 9.0]

    xy_e = coords[elems]  # (nelem, 9, 2)
    Ke = np.zeros((nelem, 18, 18), dtype=float)

    for xi_g, wx in zip(gp, gw):
        lx = lag1d(xi_g)
        dlx = dlag1d(xi_g)
        for eta_g, we in zip(gp, gw):
            le = lag1d(eta_g)
            dle = dlag1d(eta_g)
            w_g = wx * we

            dN_dxi = np.outer(dlx, le).reshape(9)
            dN_deta = np.outer(lx, dle).reshape(9)

            dx_dxi = xy_e[:, :, 0] @ dN_dxi
            dy_dxi = xy_e[:, :, 1] @ dN_dxi
            dx_deta = xy_e[:, :, 0] @ dN_deta
            dy_deta = xy_e[:, :, 1] @ dN_deta
            detJ = dx_dxi * dy_deta - dy_dxi * dx_deta

            dN_dx = (
                dy_deta[:, None] * dN_dxi[None, :] - dy_dxi[:, None] * dN_deta[None, :]
            ) / detJ[:, None]
            dN_dy = (
                -dx_deta[:, None] * dN_dxi[None, :] + dx_dxi[:, None] * dN_deta[None, :]
            ) / detJ[:, None]

            B = np.zeros((nelem, 3, 18), dtype=float)
            B[:, 0, 0::2] = dN_dx
            B[:, 1, 1::2] = dN_dy
            B[:, 2, 0::2] = dN_dy
            B[:, 2, 1::2] = dN_dx

            DB = np.einsum("ij,ejk->eik", D, B)
            Ke += (t * w_g * detJ)[:, None, None] * np.einsum("eji,ejk->eik", B, DB)

    edofs = np.empty((nelem, 18), dtype=int)
    edofs[:, 0::2] = 2 * elems
    edofs[:, 1::2] = 2 * elems + 1

    rows = np.repeat(edofs, 18, axis=1).ravel()
    cols = np.tile(edofs, (1, 18)).ravel()
    K = scipy.sparse.coo_matrix((Ke.ravel(), (rows, cols)), shape=(ndof, ndof)).tocsr()

    # Traction sigma_x = sigma_0 on x = L_half
    F = np.zeros(ndof, dtype=float)
    for ey in range(n_v):
        edge_nodes = np.array([id3(2 * n_x, 2 * ey + b) for b in (0, 1, 2)], dtype=int)
        y_edge = coords[edge_nodes, 1]
        for eta_g, w_g in zip(gp, gw):
            le = lag1d(eta_g)
            dle = dlag1d(eta_g)
            dy_deta = float(np.dot(dle, y_edge))
            F[2 * edge_nodes] += t * sigma_0 * le * dy_deta * w_g

    # Symmetry BCs: u_x = 0 on x = 0, u_y = 0 on y = 0
    fixed = []
    for iu in range(nu_nodes):
        fixed.append(2 * id12(iu, 4 * n_v))
        fixed.append(2 * id12(iu, 0) + 1)
    for ix in range(1, nx_nodes):
        fixed.append(2 * id3(ix, 0) + 1)

    free = np.ones(ndof, dtype=bool)
    free[np.array(fixed, dtype=int)] = False
    free_idx = np.flatnonzero(free)

    u = np.zeros(ndof, dtype=float)
    K_ff = K[free_idx, :][:, free_idx]
    u[free_idx] = scipy.sparse.linalg.spsolve(K_ff, F[free_idx])

    def eval_stress_at(elem_idx, xi, eta):
        nodes = elems[elem_idx]
        xy = coords[nodes]
        u_e = u[edofs[elem_idx]]
        lx = lag1d(xi)
        dlx = dlag1d(xi)
        le = lag1d(eta)
        dle = dlag1d(eta)
        dN_dxi = np.outer(dlx, le).reshape(9)
        dN_deta = np.outer(lx, dle).reshape(9)
        dx_dxi = float(np.dot(xy[:, 0], dN_dxi))
        dy_dxi = float(np.dot(xy[:, 1], dN_dxi))
        dx_deta = float(np.dot(xy[:, 0], dN_deta))
        dy_deta = float(np.dot(xy[:, 1], dN_deta))
        detJ = dx_dxi * dy_deta - dy_dxi * dx_deta
        dN_dx = (dy_deta * dN_dxi - dy_dxi * dN_deta) / detJ
        dN_dy = (-dx_deta * dN_dxi + dx_dxi * dN_deta) / detJ
        B = np.zeros((3, 18), dtype=float)
        B[0, 0::2] = dN_dx
        B[1, 1::2] = dN_dy
        B[2, 0::2] = dN_dy
        B[2, 1::2] = dN_dx
        return D @ (B @ u_e)

    crown_elem = 2 * n_v - 1  # eu = 0, ev = 2*n_v - 1; node (iu=0, jv=4*n_v) at xi=-1, eta=+1
    outer_elem = (n_u - 1) * (2 * n_v) + (2 * n_v - 1)  # xi=+1, eta=+1

    max_sigma_x_MPa = float(eval_stress_at(crown_elem, -1.0, 1.0)[0])
    outer_edge_sigma_x_MPa = float(eval_stress_at(outer_elem, 1.0, 1.0)[0])
    kt_gross = max_sigma_x_MPa / sigma_0
    net_section_nom_MPa = sigma_0 * W / (W - 2.0 * R)

    out = {
        "max_sigma_x_MPa": float(max_sigma_x_MPa),
        "stress_concentration_kt_gross": float(kt_gross),
        "net_section_nom_MPa": float(net_section_nom_MPa),
        "outer_edge_sigma_x_MPa": float(outer_edge_sigma_x_MPa),
    }
    print(json.dumps(out, indent=2))


if __name__ == "__main__":
    main()
