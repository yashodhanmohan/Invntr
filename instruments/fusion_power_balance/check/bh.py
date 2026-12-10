# Bosch-Hale 1992 D-T reactivity, coefficients as printed in MIT MFE Formulary 2014 (Table, Sec 11)
import math
BG=34.3827; MRC2=1124656.0
C=[1.17302e-9,1.51361e-2,7.51886e-2,4.60643e-3,1.35000e-2,-1.06750e-4,1.36600e-5]
def sv(T):  # m^3/s
    C1,C2,C3,C4,C5,C6,C7=C
    th=T/(1-T*(C2+T*(C4+T*C6))/(1+T*(C3+T*(C5+T*C7))))
    xi=(BG*BG/(4*th))**(1/3)
    return C1*th*math.sqrt(xi/(MRC2*T**3))*math.exp(-3*xi)*1e-6
if __name__=="__main__":
    tab={1.0:6.857e-27,1.5:6.923e-26,2.0:2.977e-25,3.0:1.867e-24,4.0:5.974e-24,5.0:1.366e-23,8.0:6.222e-23,10.0:1.136e-22,12.0:1.747e-22,15.0:2.740e-22,20.0:4.330e-22}
    for T,v in tab.items(): print(T, "%.4e"%sv(T), v, "%.2e"%(sv(T)/v-1))
    for T in [0.9,8.0,8.8,13.0,14.0,15.0,26.0]: print(T, repr(sv(T)))
