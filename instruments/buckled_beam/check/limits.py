# Independent small-deflection limits (derivation in NOTES): no use of the instruments' code.
from mpmath import mp,mpf,sin,cos,sqrt,pi,findroot,quad,diff,tan
mp.dps=25
# pinned-pinned: y = sin(K x) - x sin K ; dl/L = A^2/(2) * I(K) with A=a/L
def pp_I(K): return quad(lambda x:(K*cos(K*x)-sin(K))**2,[0,1])
def pp(K):
    A=sqrt(2/pp_I(K))   # per sqrt(dl/L)
    th_in=A*(K*cos(K)-sin(K)); th_out=A*(K-sin(K)); m_in=A*K**2*sin(K)
    return th_in,th_out,m_in
def argmax(f,k0): return findroot(lambda k: diff(f,k),k0)
for name,idx,k0 in [('pp theta_in_lim',0,1.92*pi),('pp theta_out_max',1,1.56*pi),('pp M_in_lim',2,1.58*pi)]:
    f=lambda k: abs(pp(k)[idx]); k=argmax(f,k0); print(name, f(k), 'kL/pi', k/pi)
K1=findroot(lambda k: tan(k)-k,4.49)
def fp(K):
    s,c=sin(K),cos(K); C=(K-s)/(1-c)
    yp=lambda x:K*cos(K*x)+C*K*sin(K*x)-K
    ypp=lambda x:-K**2*sin(K*x)+C*K**2*cos(K*x)
    A=sqrt(2/quad(lambda x:yp(x)**2,[0,1]))
    return A*yp(1), A*ypp(1), A*ypp(0)
for name,idx,k0 in [('fp theta_in_lim',0,7.59),('fp M_in_lim',1,6.49)]:
    f=lambda k: (fp(k)[idx]) ; k=argmax(lambda kk: abs(fp(kk)[idx]),k0); print(name, abs(f(k)),'kL',k)
kal=argmax(lambda kk: abs(fp(kk)[0]),7.59); print('fp M_out at angle limit', abs(fp(kal)[2]))
print('fp theta_stable',abs(fp(K1)[0]),'M_stable',abs(fp(K1)[2]))

# Switching energy (stable state to angle limit), normalised by (EI/L)(dl/L): with y = amp*phi(x/L),
# dl/L = (amp/L)^2 I/2 and U = (EI/2L)(amp/L)^2 J, so U/((EI/L)(dl/L)) = J/I, I = int phi'^2, J = int phi''^2.
def u_norm(phi1, phi2):
    return quad(lambda x: phi2(x) ** 2, [0, 1]) / quad(lambda x: phi1(x) ** 2, [0, 1])
def pp_u(K): return u_norm(lambda x: K * cos(K * x) - sin(K), lambda x: -K**2 * sin(K * x))
def fp_u(K):
    C = (K - sin(K)) / (1 - cos(K))
    return u_norm(lambda x: K * cos(K * x) + C * K * sin(K * x) - K, lambda x: -K**2 * sin(K * x) + C * K**2 * cos(K * x))
kal_pp = argmax(lambda k: abs(pp(k)[0]), 1.92 * pi); kal_fp = argmax(lambda kk: abs(fp(kk)[0]), 7.59)
e_pp = pp_u(kal_pp) - pp_u(pi); e_fp = fp_u(kal_fp) - fp_u(K1)
print('pp stable u (pi^2)', pp_u(pi), 'switch u', e_pp, 'dU/dK at limit', diff(pp_u, kal_pp))
print('fp stable u (K1^2)', fp_u(K1), 'switch u', e_fp, 'dU/dK at limit', diff(fp_u, kal_fp))
