export interface ReceiptInfo {
  id: string;
  tool: string;
  title: string;
  summary: string;
  gate: string;
  lineage: string;
  units: string;
  hash: string;
  readingKey: string;
  readingVal: string;
}

export interface StarterInvention {
  id: string;
  tag: string;
  title: string;
  desc: string;
  prompt: string;
}

export const STARTERS: StarterInvention[] = [
  {
    id: "water-air",
    tag: "WATER & SUN",
    title: "Water From Thin Air",
    desc: "Pull 5 litres of drinking water a day out of dry air using only sunlight, under $150.",
    prompt:
      "I want a backyard box that pulls 5 litres of clean drinking water a day out of dry air, powered only by the sun, and costs under $150 to build.",
  },
  {
    id: "cool-room",
    tag: "HOME & HEAT",
    title: "Cool a Bedroom With Zero AC",
    desc: "Drop indoor summer heat by 7 C using shade, airflow, and night-sky cooling.",
    prompt:
      "Design a zero-electricity passive cooling setup that drops a sunny 15 m2 bedroom by at least 7 C on a 38 C afternoon.",
  },
  {
    id: "camp-wind",
    tag: "CAMPING & POWER",
    title: "Pocket Wind Phone Charger",
    desc: "Foldable backpack wind turbine that charges a phone in 2 hours in a light breeze.",
    prompt:
      "Build a foldable camping wind charger under 400 g that charges a smartphone in 2 hours in a 15 km/h breeze.",
  },
  {
    id: "quiet-drone",
    tag: "FLIGHT & SOUND",
    title: "Whisper-Quiet Balcony Drone",
    desc: "A small delivery drone quiet enough (under 40 dB) that neighbours never hear it.",
    prompt:
      "Design a small 500 g payload balcony drone that stays below 40 dB at 10 metres away.",
  },
  {
    id: "greenhouse",
    tag: "GARDEN & SOLAR",
    title: "Self-Watering Greenhouse",
    desc: "Zero-electronics wax-piston vent and gravity dripper that keeps plants alive for 3 weeks.",
    prompt:
      "Design a zero-electronics backyard greenhouse that opens its own vent above 28 C and waters tomatoes for 21 days.",
  },
  {
    id: "bike-light",
    tag: "BIKE & ENERGY",
    title: "No-Battery Bike Headlight",
    desc: "Wheel-magnet generator with bright beam and 5-minute standlight when stopped at red lights.",
    prompt:
      "Design a contactless wheel-magnet bike headlight with 300 lumens while riding and a 5-minute standlight at red lights.",
  },
];

export const WATER_RECEIPTS: Record<string, ReceiptInfo> = {
  r0412: {
    id: "r0412",
    tool: "humidity & heat",
    title: "r0412 · humidity & heat",
    summary: "Yield 5.4 L/day · 25% dry air · 0 W wall power",
    gate: "psychro_sorbent 0.1.0 · 9/9 known answers passed",
    lineage: "r0408 weather -> r0410 sorbent -> r0412 yield",
    units: "4 inputs unit-checked (m2, %, hr, K)",
    hash: "sha256:6b21a94e...c702",
    readingKey: "daily_water_yield",
    readingVal: "5.40 L/day",
  },
  r0419: {
    id: "r0419",
    tool: "solar & parts",
    title: "r0419 · solar & parts",
    summary: "Parts $128 · Size 60x40 cm · Max temp 78 C",
    gate: "solar_enclosure 0.1.0 · 6/6 known answers passed",
    lineage: "r0412 yield -> r0415 glass_lid -> r0419 bom",
    units: "5 inputs unit-checked (cm, W/m2, K, kg, USD)",
    hash: "sha256:9f04d11b...3a88",
    readingKey: "total_parts_cost",
    readingVal: "$128.00",
  },
};

export interface WaterParams {
  widthCm: number;
  humidityPct: number;
  sunHours: number;
}

export function computeWaterMetrics(p: WaterParams) {
  // Simple physically-scaled interactive preview model (baseline: 60 cm, 25%, 7.5h -> 5.4 L/day, $128, 78 C)
  const areaScale = (p.widthCm / 60) ** 1.75;
  const humScale = Math.pow(p.humidityPct / 25, 0.65);
  const sunScale = Math.min(1.3, p.sunHours / 7.5);
  const yieldL = +(5.4 * areaScale * humScale * sunScale).toFixed(1);
  const costUsd = Math.round(42 + 86 * (p.widthCm / 60) ** 1.35);
  const maxTempC = Math.round(62 + 2.13 * p.sunHours);
  return { yieldL, costUsd, maxTempC };
}
