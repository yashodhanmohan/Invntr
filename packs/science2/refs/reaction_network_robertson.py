from math import *
import sys
print(exp(-3),1-exp(-3),log(2)/0.3, 2*(exp(-5)-exp(-10)), log(8/3)/2.5, sqrt(5)-1,(3-sqrt(5))/2, log(1e4)/9999, 1e-4**(1/9999), 1e4/9999*exp(-5), 0.5*(1-exp(-20)))
s6=sqrt(6)
A=[[(88-7*s6)/360,(296-169*s6)/1800,(-2+3*s6)/225],[(296+169*s6)/1800,(88+7*s6)/360,(-2-3*s6)/225],[(16-s6)/36,(16+s6)/36,1/9]]
def f(y):
    a,b,c=y
    return [-0.04*a+1e4*b*c, 0.04*a-1e4*b*c-3e7*b*b, 3e7*b*b]
def J(y):
    a,b,c=y
    return [[-0.04,1e4*c,1e4*b],[0.04,-1e4*c-6e7*b,-1e4*b],[0,6e7*b,0]]
def solve(M,r):
    n=len(r); M=[row[:]+[r[i]] for i,row in enumerate(M)]
    for i in range(n):
        p=max(range(i,n),key=lambda k:abs(M[k][i])); M[i],M[p]=M[p],M[i]
        for k in range(i+1,n):
            m=M[k][i]/M[i][i]
            if m:
                for j in range(i,n+1): M[k][j]-=m*M[i][j]
    x=[0]*n
    for i in reversed(range(n)):
        x[i]=(M[i][n]-sum(M[i][j]*x[j] for j in range(i+1,n)))/M[i][i]
    return x
def step(y,h):
    Z=[0.0]*9
    for it in range(50):
        Y=[[y[k]+Z[3*i+k] for k in range(3)] for i in range(3)]
        F=[f(Yi) for Yi in Y]; Js=[J(Yi) for Yi in Y]
        G=[Z[3*i+k]-h*sum(A[i][j]*F[j][k] for j in range(3)) for i in range(3) for k in range(3)]
        M=[[(1.0 if (i==j and k==l) else 0.0)-h*A[i][j]*Js[j][k][l] for j in range(3) for l in range(3)] for i in range(3) for k in range(3)]
        d=solve(M,[-g for g in G])
        Z=[z+dz for z,dz in zip(Z,d)]
        if max(abs(dz)/(abs(y[k%3])+1e-10) for k,dz in enumerate(d))<1e-15: break
    return [y[k]+Z[6+k] for k in range(3)]
def run(h0,ratio,cap,T=40.0):
    y=[1.0,0.0,0.0]; t=0.0; h=h0; n=0
    while t<T:
        h=min(h,cap)
        if t+h>T: h=T-t
        y=step(y,h); t+=h; h*=ratio; n+=1
        if T-t<1e-13: break
    return y,n
for h0,ratio,cap in [(1e-7,1.02,0.02),(5e-8,1.01,0.01),(2.5e-8,1.005,0.005)]:
    y,n=run(h0,ratio,cap); print(n,['%.12e'%v for v in y],sum(y)-1)
