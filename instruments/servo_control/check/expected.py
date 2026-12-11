"""Expected values for servo_control's known answers 4, 5, 7 (mpmath, numpy). Run: python3 -I expected.py"""
from mpmath import mp, exp, findroot, e
import numpy as np
mp.dps = 30
f = lambda x: (1 + x) * exp(-x)   # critically damped error after a unit step, x = w_n t
x10 = findroot(lambda x: f(x) - 0.9, 0.5); x90 = findroot(lambda x: f(x) - 0.1, 3.9); xs = findroot(lambda x: f(x) - 0.02, 5.8)
print("4 rise", (x90 - x10) / 10, "settle", xs / 10)
print("5 energy J w_n^2/e^2", 100 / e**2)
print("7 roots of s^3+20s^2+100s+100", np.roots([1, 20, 100, 100]))
