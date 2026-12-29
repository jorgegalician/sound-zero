/* Windowed-sinc interpolation between two sample rates. The kernel is designed on a control thread;
 * `sz_rs_at` runs on the audio thread and never waits or allocates (I2). */
#ifndef SOUND_ZERO_CA_RESAMPLE_H
#define SOUND_ZERO_CA_RESAMPLE_H

#include <math.h>

enum { SZ_RS_TAPS = 64, SZ_RS_PHASES = 256 };

typedef struct sz_rs_kernel {
    float h[SZ_RS_PHASES + 1][SZ_RS_TAPS];
} sz_rs_kernel_t;

static inline double sz_rs_bessel0(double x) {
    double sum = 1.0, term = 1.0;
    for (int k = 1; k < 40; ++k) {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
    }
    return sum;
}

/* `step` = source samples per output sample. Above 1 the kernel also removes what would alias. */
static inline void sz_rs_design(sz_rs_kernel_t *k, double step) {
    const double beta = 8.0, half = SZ_RS_TAPS / 2;
    const double cutoff = 0.92 * (step > 1.0 ? 1.0 / step : 1.0);
    for (int p = 0; p <= SZ_RS_PHASES; ++p) {
        double row[SZ_RS_TAPS], sum = 0.0;
        for (int t = 0; t < SZ_RS_TAPS; ++t) {
            const double x = t - (half - 1.0) - (double)p / SZ_RS_PHASES;
            const double edge = 1.0 - (x / half) * (x / half);
            const double arg = M_PI * cutoff * x;
            const double sinc = fabs(arg) < 1e-9 ? 1.0 : sin(arg) / arg;
            row[t] = edge > 0.0 ? sinc * sz_rs_bessel0(beta * sqrt(edge)) : 0.0;
            sum += row[t];
        }
        for (int t = 0; t < SZ_RS_TAPS; ++t) k->h[p][t] = (float)(row[t] / sum);
    }
}

/* The value at `frac` (0..1) past source sample `x[SZ_RS_TAPS / 2 - 1]`. */
static inline float sz_rs_at(const sz_rs_kernel_t *k, const float *x, double frac) {
    const double at = frac * SZ_RS_PHASES;
    int p = (int)at;
    if (p > SZ_RS_PHASES - 1) p = SZ_RS_PHASES - 1;
    const float w = (float)(at - p);
    const float *a = k->h[p], *b = k->h[p + 1];
    float ya = 0.0f, yb = 0.0f;
    for (int t = 0; t < SZ_RS_TAPS; ++t) {
        ya += a[t] * x[t];
        yb += b[t] * x[t];
    }
    return ya + w * (yb - ya);
}

#endif /* SOUND_ZERO_CA_RESAMPLE_H */
