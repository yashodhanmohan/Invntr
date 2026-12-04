"""Invntr instrument: pendulum period at any amplitude (standard library only)."""
import json
import math

req = json.load(open("request.json"))["inputs"]
L, g, a = req["length"], req["g"], math.radians(req["amplitude"])
k = g / L
T0 = 2 * math.pi / math.sqrt(k)
dt = T0 / 20000


def acc(th):
    return -k * math.sin(th)


# Release at rest from +a; the bob first passes theta = 0 at a quarter period.
th, om, t = a, 0.0, 0.0
while True:
    k1t, k1o = om, acc(th)
    k2t, k2o = om + dt / 2 * k1o, acc(th + dt / 2 * k1t)
    k3t, k3o = om + dt / 2 * k2o, acc(th + dt / 2 * k2t)
    k4t, k4o = om + dt * k3o, acc(th + dt * k3t)
    nth = th + dt / 6 * (k1t + 2 * k2t + 2 * k3t + k4t)
    nom = om + dt / 6 * (k1o + 2 * k2o + 2 * k3o + k4o)
    if nth <= 0:
        quarter = t + dt * th / (th - nth)
        break
    th, om, t = nth, nom, t + dt
T = 4 * quarter
json.dump({"values": {"period": T, "period_small_angle": T0, "ratio": T / T0}}, open("result.json", "w"))
