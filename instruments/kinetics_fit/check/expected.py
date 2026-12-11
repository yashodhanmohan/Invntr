"""Known answers for kinetics_fit, worked outside the instrument with mpmath at 50 digits.
Run: python3 -I expected.py

Cases with noise are built so that the answer is known in closed form: the residuals r are chosen
orthogonal to the columns of the Jacobian J at the chosen parameters (J^T r = 0, the first-order
condition of least squares), and the Hessian J^T J - sum r_i d2f_i is checked to be positive
definite, so the chosen parameters are a strict local minimum of the sum of squares.
R^2 = 1 - sum r^2 / sum (y - mean y)^2 and RMSE = sqrt(sum r^2 / n) follow exactly."""
import json
import mpmath as mp
mp.mp.dps = 50

def project_out(J, v):
    # v minus its projection on the column space of J (J is n x p, list of rows)
    Jm = mp.matrix(J); vm = mp.matrix(v)
    coef = mp.lu_solve(Jm.T * Jm, Jm.T * vm)
    return [vm[i] - (Jm * coef)[i] for i in range(len(v))]

def report(name, x, f, J, H2, r, extra=""):
    y = [f[i] + r[i] for i in range(len(x))]
    n = len(x); ybar = sum(y) / n
    ss = sum(ri ** 2 for ri in r); st = sum((yi - ybar) ** 2 for yi in y)
    Jm = mp.matrix(J)
    H = Jm.T * Jm - sum((r[i] * H2[i] for i in range(n)), mp.zeros(Jm.cols, Jm.cols))
    ev = mp.eigsy(H)[0]
    jtr = max(abs(v) for v in (Jm.T * mp.matrix(r)))
    print(f"{name}: y = {json.dumps([float(v) for v in y])}")
    print(f"   r2 = {mp.nstr(1 - ss / st, 17)}  rmse = {mp.nstr(mp.sqrt(ss / n), 17)}  max|J^T r| = {mp.nstr(jtr, 3)}  Hessian eigenvalues {[mp.nstr(e, 4) for e in ev]} {extra}")

# Case 3 (cited): NIST StRD Misra1d certified values.
b1, b2 = mp.mpf("4.3736970754E+02"), mp.mpf("3.0227324449E-04")
print("case 3 Misra1d: vmax = b1 =", b1, " km = 1/b2 =", mp.nstr(1 / b2, 17), " rmse = sqrt(RSS/14) =", mp.nstr(mp.sqrt(mp.mpf("5.6419295283E-02") / 14), 17))

# Case 4: Michaelis-Menten, Vmax 10, Km 2, residuals orthogonal to J.
V, K = mp.mpf(10), mp.mpf(2)
x = [mp.mpf(v) for v in (1, 2, 4, 8, 16)]
f = [V * s / (K + s) for s in x]
J = [[s / (K + s), -V * s / (K + s) ** 2] for s in x]
H2 = [mp.matrix([[0, -s / (K + s) ** 2], [-s / (K + s) ** 2, 2 * V * s / (K + s) ** 3]]) for s in x]
r = project_out(J, [mp.mpf(v) for v in (0.1, -0.2, 0.15, -0.1, 0.05)])
report("case 4 MM Vmax=10 Km=2", x, f, J, H2, r)

# Case 5: exact 4PL, top 90 (at x -> 0), bottom 10, IC50 3, Hill 2; with [S] = 30, Km 10: Ki = 3/4.
t, b, c, h = 90, 10, 3, 2
xs = [0.3, 1, 2, 3, 5, 10, 30]
print("case 5 exact 4PL: y =", json.dumps([float(b + (t - b) / (1 + (mp.mpf(s) / c) ** h)) for s in xs]), " Ki =", 3 / (1 + 30 / 10))

# Case 6: rising curve, response 5 at x -> 0 and 100 at x -> inf, EC50 4, Hill 1.5.
t, b, c, h = 5, 100, 4, mp.mpf(1.5)
xs = [0.5, 1, 2, 4, 8, 16, 32]
print("case 6 rising 4PL: y =", json.dumps([float(b + (t - b) / (1 + (mp.mpf(s) / c) ** h)) for s in xs]))

# Case 7: 4PL with residuals orthogonal to J: top 100, bottom 0, IC50 2, Hill 1.
t, b, c, h = mp.mpf(100), mp.mpf(0), mp.mpf(2), mp.mpf(1)
x = [mp.mpf(v) for v in (0.125, 0.5, 1, 2, 4, 8, 32)]
def parts(s):
    u = (s / c) ** h; L = mp.log(s / c)
    f = b + (t - b) / (1 + u)
    g = [1 / (1 + u), u / (1 + u), (t - b) * u * h / (c * (1 + u) ** 2), -(t - b) * u * L / (1 + u) ** 2]
    return f, g
f = [parts(s)[0] for s in x]; J = [parts(s)[1] for s in x]
def hess(s):  # second derivatives by mpmath numerical differentiation of the exact gradient
    p0 = [t, b, c, h]
    def grad(p):
        tt, bb, cc, hh = p
        u = (s / cc) ** hh; L = mp.log(s / cc)
        return [1 / (1 + u), u / (1 + u), (tt - bb) * u * hh / (cc * (1 + u) ** 2), -(tt - bb) * u * L / (1 + u) ** 2]
    M = mp.zeros(4, 4)
    for j in range(4):
        e = mp.mpf("1e-20")
        pp = list(p0); pm = list(p0); pp[j] += e; pm[j] -= e
        gp, gm = grad(pp), grad(pm)
        for i in range(4):
            M[i, j] = (gp[i] - gm[i]) / (2 * e)
    return M
H2 = [hess(s) for s in x]
r = project_out(J, [mp.mpf(v) for v in (1.0, -1.5, 0.8, 1.2, -1.0, 0.5, -0.3)])
report("case 7 4PL top=100 bottom=0 IC50=2 h=1", x, f, J, H2, r)
