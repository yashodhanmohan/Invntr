"""Independent reference for fusion_power_balance known answers.
Formulas: Wurzel & Hsu, Phys. Plasmas 29, 062103 (2022) [arXiv:2105.10954v4] Eqs. (6),(7),(11),(16),(22),(D1),(D2);
MIT MFE Formulary 2014 Sec. 12.2.1 (dilution, Z_eff bremsstrahlung). Written separately from the Rust instrument."""
import math, json
from bh import sv
MEV=1.602176634e-13; KEV=1.602176634e-16; EF=17.6; EA=3.5; CB=5.34e-37; MEC2=510.99895
def gam(T,Z):
    t=T/MEC2
    return Z*(1+1.78*t**1.34)+2.12*t*(1+1.1*t+t*t-1.25*t**2.5)
def model(n,T,s,tau,Z=1.0,ZI=None,ft=0.5,V=None,brems=True,rel=False,Qt=None):
    if ZI: fd=(ZI-Z)/(ZI-1); fimp=(Z-1)/(ZI*(ZI-1))
    else: fd=1.0; fimp=0.0
    nf=fd*n; ni=nf+fimp*n
    A=ft*(1-ft)*fd*fd*s*EF*MEV           # P_fus / n_e^2
    Bz=(gam(T,Z) if rel else Z)
    B=(CB*Bz*math.sqrt(T)) if brems else 0.0  # P_br / n_e^2
    c=1.5*(1+ni/n)*T*KEV                  # W / n_e
    Pf=A*n*n; Pa=Pf*EA/EF; Pb=B*n*n; W=c*n; Pc=W/tau; Pext=Pc+Pb-Pa
    o=dict(P_fusion_W_m3=Pf,P_alpha_W_m3=Pa,P_neutron_W_m3=Pf-Pa,P_brems_W_m3=Pb,W_thermal_J_m3=W,P_conduction_W_m3=Pc,P_external_W_m3=Pext,
           n_tauE_s_m3=n*tau,triple_product_keV_s_m3=n*T*tau,fuel_ion_fraction=fd,ion_density_ratio=ni/n)
    if Pf>0 and Pext>0: o['Q']=Pf/Pext
    def req(Qinv,BB):
        den=A*(EA/EF+Qinv)-BB
        return c/den if den>0 else None
    for lab,qi in [('Q1',1.0),('Q10',0.1),('ignition',0.0)]+([('target',1/Qt)] if Qt else []):
        r=req(qi,B); o['n_tauE_required_'+lab+'_s_m3']=r; o['triple_required_'+lab+'_keV_s_m3']=(r*T if r else None)
        o['reachable_'+lab]=r is not None
        if r: o['ratio_'+lab]=n*tau/r
        r0=req(qi,0.0); o['triple_required_'+lab+'_no_radiation_keV_s_m3']=(r0*T if r0 else None)
    if V:
        for k,kk in [('P_fusion_W_m3','P_fusion_MW'),('P_alpha_W_m3','P_alpha_MW'),('P_brems_W_m3','P_brems_MW'),('P_conduction_W_m3','P_conduction_MW'),('P_external_W_m3','P_external_MW')]: o[kk]=o[k]*V/1e6
        o['W_thermal_MJ']=W*V/1e6
    o['brems_relativistic_factor']=gam(T,Z)/Z
    return o
if __name__=="__main__":
    for T in [14.0,26.0,4.2,4.4,8.0,15.0,20.0,0.9]: print(T, repr(sv(T)))
    m=model(1e20,14.0,sv(14.0),1.0); print('14keV ign',m['triple_required_ignition_keV_s_m3'],'Q1',m['triple_required_Q1_keV_s_m3'])
    m=model(1e20,26.0,sv(26.0),1.0); print('26keV ntau ign',m['n_tauE_required_ignition_s_m3'],'Q1',m['n_tauE_required_Q1_s_m3'])
