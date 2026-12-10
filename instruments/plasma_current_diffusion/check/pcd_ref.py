"""Independent reference for plasma_current_diffusion known answers.
Formulas: NRL Plasma Formulary 2019 p.29 (eta_perp), p.34 (Coulomb log, electron-ion), p.37 (tau_e), p.38 (0.51 j_par);
Wesson Tokamaks 3rd ed. p.71-72 and Freidberg, Plasma Physics and Fusion Energy p.281, 538-539, as quoted in the MIT MFE
Formulary 2014 Secs. 5.6.1, 10.3, 10.7; Fitzpatrick, Nucl. Fusion 66, 016012 (2026) Eqs. (8),(15). Separate from the Rust code."""
import math
e=1.602176634e-19; me=9.1093837015e-31; eps0=8.8541878128e-12; mu0=1.25663706212e-6
def lnlam(TeV,ne_m3,Z):
    ncm=ne_m3*1e-6
    if TeV<10*Z*Z: return 23-math.log(math.sqrt(ncm)*Z*TeV**-1.5)
    return 24-math.log(math.sqrt(ncm)/TeV)
def eta_perp(TeV,Z,lnL):  # ohm m; m_e/(n e^2 tau_e) with tau_e from NRL p.37 in SI, times Z
    T=TeV*e
    return Z*e*e*math.sqrt(me)*lnL/(6*math.sqrt(2)*math.pi**1.5*eps0**2*T**1.5)
def run(TkeV,n,Z=1.0,lnL=None,a=None,kappa=1.0,R0=None,neo="none",r=None,I_MA=None,li=0.8,pulse=None,flux=None):
    TeV=TkeV*1000; L=lnL if lnL is not None else lnlam(TeV,n,Z)
    ep=eta_perp(TeV,Z,L); epar=0.51*ep
    f=1.0
    if neo=="local": f=1/(1-math.sqrt(r/R0))**2
    if neo=="volume_average": eps=a/R0; f=1/(1-1.31*math.sqrt(eps)+0.46*eps)
    eta=epar*f
    o=dict(coulomb_logarithm=L,eta_perp_spitzer_ohm_m=ep,eta_parallel_spitzer_ohm_m=epar,neoclassical_factor=f,eta_ohm_m=eta)
    if a:
        o['tau_R_s']=mu0*a*a/eta; o['tau_R_elongated_s']=mu0*kappa*a*a/eta
        if pulse: o['n_tau_R_in_pulse']=pulse/o['tau_R_s']; o['n_tau_R_elongated_in_pulse']=pulse/o['tau_R_elongated_s']
    if R0 and a:
        Rp=eta*2*R0/(a*a*kappa); o['plasma_resistance_ohm']=Rp
        Le=mu0*R0*(math.log(8*R0/a)-2); Li=mu0*R0*li/2; o['L_external_H']=Le; o['L_internal_H']=Li; o['L_plasma_H']=Le+Li
        if I_MA:
            I=I_MA*1e6; V=Rp*I; o['loop_voltage_V']=V; o['ohmic_power_W']=V*I; o['flux_inductive_Vs']=(Le+Li)*I
            if pulse: o['flux_resistive_Vs']=V*pulse; o['flux_total_Vs']=V*pulse+(Le+Li)*I
            if flux: o['inductive_flat_top_limit_s']=(flux-(Le+Li)*I)/V
    return o
if __name__=="__main__":
    for nm,a in [("ITER",2.0),("SPARC",0.57),("JET",0.96)]: print(nm, run(7.0,1e20,Z=2.0,lnL=15.0,a=a)['tau_R_s'])
    print('NRL perp',run(0.1,1e19,lnL=10.0)['eta_perp_spitzer_ohm_m'], 1.03e-6)
    print('Wesson',run(1.0,1e19,lnL=17.0)['eta_parallel_spitzer_ohm_m'], 1.65e-9*17)
    o=run(8.8,1.01e20,Z=1.66,a=2.0,kappa=1.7,R0=6.2,I_MA=15.0); print('ITER Vloop spitzer',o['loop_voltage_V'],o['coulomb_logarithm'])
    o=run(8.8,1.01e20,Z=1.66,a=2.0,kappa=1.7,R0=6.2,I_MA=15.0,neo="volume_average"); print('ITER Vloop neo',o['loop_voltage_V'])
    o=run(8.8,1e20,Z=1.0,lnL=17.0,a=2.0,kappa=1.7,R0=6.2,I_MA=15.0,neo="volume_average"); eps=2/6.2
    print('Freidberg P_ohm MW ours',o['ohmic_power_W']/1e6,'formula',5.6e-2*6.2*225/((1-1.31*math.sqrt(eps)+0.46*eps)*4*1.7*8.8**1.5))
    o=run(0.9,1e19,Z=1.5,a=0.3,pulse=11339); print('HH70 a=0.3',o)
