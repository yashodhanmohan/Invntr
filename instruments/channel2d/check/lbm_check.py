# Independent D2Q9 BGK check (numpy), written from the method: half-way bounce-back walls,
# force added after collision as 3 w_i c_ix g rho, velocity reported as sum(c f)/rho + g/2.
import numpy as np, math, sys
cx=np.array([0,1,0,-1,0,1,-1,-1,1]); cy=np.array([0,0,1,0,-1,1,1,-1,-1])
w=np.array([4/9]+[1/9]*4+[1/36]*4); opp=[0,3,4,1,2,7,8,5,6]
def run(ny,tau,u_t,steps):
    nu=(tau-0.5)/3; H=ny-2; g=8*nu*u_t/H**2
    f=np.zeros((9,ny)); f[:]=w[:,None]
    for _ in range(steps):
        rho=f.sum(0); ux=(cx[:,None]*f).sum(0)/rho; uy=(cy[:,None]*f).sum(0)/rho
        cu=3*(cx[:,None]*ux+cy[:,None]*uy); usq=1.5*(ux**2+uy**2)
        feq=rho*w[:,None]*(1+cu+0.5*cu**2-usq)
        fn=f-(f-feq)/tau+3*w[:,None]*cx[:,None]*g*rho
        # walls (nodes 0, ny-1): bounce-back replaces collision there
        for y in (0,ny-1): fn[:,y]=f[opp,y]
        # stream in y (x-invariant)
        f=np.stack([np.roll(fn[q],cy[q]) for q in range(9)])
    rho=f.sum(0); u=(cx[:,None]*f).sum(0)/rho+g/2
    yc=np.arange(1,ny-1)-0.5; ue=g/(2*nu)*yc*(H-yc)
    return np.max(u[1:-1]), np.max(ue), np.max(np.abs(u[1:-1]-ue))/np.max(ue)
for tau in [0.8, 0.5+math.sqrt(3)/4, 1.2]:
    print(tau, run(18,tau,0.05,int(sys.argv[1])))
