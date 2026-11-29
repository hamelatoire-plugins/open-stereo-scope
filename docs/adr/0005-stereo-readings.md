---
status: accepted (built)
---

# What correlation, width and balance mean

All three are running means over 300 ms, the integration time of most correlation meters, so they follow a mix without flickering.

- **Correlation** is `mean(L·R) / sqrt(mean(L²) · mean(R²))`: +1 for mono, 0 for unrelated channels, -1 for one channel inverted. When one channel is silent it reads 0, since there is nothing to correlate with, and silence on both reads +1.
- **Width** is the side energy over the mid energy, `mean(S²) / mean(M²)`, as a percentage: 0% for mono, 100% when the side is as loud as the mid (unrelated channels of equal level, or one channel alone), and above 100% when the side is louder, which means the channels are partly out of phase. The meter shows up to 200%.
- **Balance** is `10·log10(mean(L²) / mean(R²))` in dB, positive when the left is louder. The bar is full at 12 dB.

Mid and side are scaled by a half, `M = (L+R)/2` and `S = (L-R)/2`, so a mono signal's mid reads the same level as each channel and the M and S meters share the L and R meters' scale.

## Considered Options

- **Width as `1 - correlation`, as the spectrum analyzer shows it:** it can't tell a wide mix from one channel louder than the other, and it doesn't depend on level. The side-to-mid ratio is what a mid/side processor changes, so a mix engineer can act on it.
- **Mid and side scaled by `1/√2`:** keeps the energy, but then mono reads 3 dB above each channel on the M meter.

## Consequences

- One channel alone reads 100% width and 0 correlation. That is right for the energy, but surprising at first, so the README says so.
