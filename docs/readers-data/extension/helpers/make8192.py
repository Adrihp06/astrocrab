# 8192x8192 int16 with the recipe of s_i16_plain (same generator, bigger side), and the manifest of that single case.
import sys
sys.path.insert(0, sys.argv[1])
import gen_data as G
import fitsref as F
import numpy as np
g = G.Gen(sys.argv[2], sys.argv[3], sys.argv[4])
n = 8192
i16 = np.clip(G.sky(n, n, 11, bias=1000, sigma=30, peak=30000), -32768, 32767).astype(np.int16)
g.plain("s_i16_plain_8192.fits", i16, 16, "speed", "int16 8192")
F.dump_json(sys.argv[2] + "/manifest.json", {"cases": g.cases, "numpy": np.__version__})
