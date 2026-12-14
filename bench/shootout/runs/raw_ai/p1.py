import json


def main():
    E = 200000.0  # MPa
    nu = 0.30
    r_i = 50.0  # mm
    r_o = 100.0  # mm
    P = 100.0  # MPa

    # Lame constants for open-ended cylinder (sigma_z = 0)
    factor = P * (r_i ** 2) / (r_o ** 2 - r_i ** 2)

    def sigma_r(r):
        return factor * (1.0 - (r_o / r) ** 2)

    def sigma_theta(r):
        return factor * (1.0 + (r_o / r) ** 2)

    def radial_disp(r):
        return (r / E) * (sigma_theta(r) - nu * sigma_r(r))

    sr_bore = sigma_r(r_i)
    st_bore = sigma_theta(r_i)
    vm_bore = (sr_bore ** 2 - sr_bore * st_bore + st_bore ** 2) ** 0.5
    st_mid = sigma_theta(75.0)
    u_bore = radial_disp(r_i)
    u_outer = radial_disp(r_o)

    out = {
        "bore_hoop_stress_MPa": float(st_bore),
        "bore_radial_stress_MPa": float(sr_bore),
        "bore_von_mises_MPa": float(vm_bore),
        "mid_hoop_stress_MPa": float(st_mid),
        "bore_radial_disp_mm": float(u_bore),
        "outer_radial_disp_mm": float(u_outer),
    }
    print(json.dumps(out, indent=2))


if __name__ == "__main__":
    main()
