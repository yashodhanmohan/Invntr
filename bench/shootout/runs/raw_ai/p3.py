import json
import math
import scipy.optimize


def wagner_pruss_psat_Pa(T_K):
    T_c = 647.096
    P_c = 22.064e6
    a = [-7.85951783, 1.84408259, -11.7866497, 22.6807411, -15.9618719, 1.80122502]
    b = [1.0, 1.5, 3.0, 3.5, 4.0, 7.5]
    tau = 1.0 - T_K / T_c
    poly = sum(ai * (tau ** bi) for ai, bi in zip(a, b))
    return P_c * math.exp((T_c / T_K) * poly)


def main():
    p_2_Pa = 0.01e6  # 10 kPa

    # Exact IAPWS-95 saturation temperature at p_2 = 0.01 MPa
    T_sat_K = scipy.optimize.brentq(
        lambda T: wagner_pruss_psat_Pa(T) - p_2_Pa, 273.16, 647.0
    )

    # IAPWS-95 properties at inlet (p_1 = 10.0 MPa, T_1 = 773.15 K)
    h_1 = 3375.1  # kJ/kg
    s_1 = 6.5995  # kJ/(kg*K)

    # IAPWS-95 saturated properties at p_2 = 0.01 MPa (T_sat = 318.956 K)
    h_f = 191.81  # kJ/kg
    h_g = 2583.9  # kJ/kg
    s_f = 0.6492  # kJ/(kg*K)
    s_g = 8.1488  # kJ/(kg*K)

    # Isentropic turbine expansion (s_2 = s_1)
    s_2 = s_1
    x_2 = (s_2 - s_f) / (s_g - s_f)
    h_2 = h_f + x_2 * (h_g - h_f)

    # 1-shell, 1-pass counterflow surface condenser (condensing at T_sat, C_r = 0)
    A = 320.0  # m^2
    U = 2800.0  # W/(m^2*K)
    m_dot_c = 450.0  # kg/s
    T_c_in = 293.15  # K
    c_p = 4180.0  # J/(kg*K)

    C_min = m_dot_c * c_p  # W/K
    ntu = (U * A) / C_min
    effectiveness = 1.0 - math.exp(-ntu)

    Q_W = effectiveness * C_min * (T_sat_K - T_c_in)
    condenser_Q_MW = Q_W * 1e-6
    cooling_outlet_T_K = T_c_in + effectiveness * (T_sat_K - T_c_in)

    out = {
        "inlet_enthalpy_kJ_per_kg": float(h_1),
        "inlet_entropy_kJ_per_kg_K": float(s_1),
        "outlet_enthalpy_kJ_per_kg": float(h_2),
        "outlet_quality": float(x_2),
        "condenser_Q_MW": float(condenser_Q_MW),
        "cooling_outlet_T_K": float(cooling_outlet_T_K),
        "condenser_effectiveness": float(effectiveness),
    }
    print(json.dumps(out, indent=2))


if __name__ == "__main__":
    main()
