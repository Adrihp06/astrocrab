import java.io.File;
import java.io.FileOutputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayList;
import java.util.List;
import nom.tam.fits.BasicHDU;
import nom.tam.fits.Fits;
import nom.tam.fits.Header;
import nom.tam.fits.ImageHDU;
import nom.tam.image.compression.hdu.CompressedImageHDU;

/**
 * nom.tam.fits (HEASARC, Java) in the common protocol of the readers study:
 * java -cp ... NomRunner FILE HDU OP DTYPE REPS WARMUP THREADS [PLANE|-] [DUMP]
 * Physical values come from ImageData.convertTo(float|double), which applies BSCALE, BZERO and BLANK (README, version
 * 1.20 and later). A crop of a plain image uses ImageTiler, which returns STORED numbers; when the header asks for a
 * scale or BLANK, the crop is cut by the harness from the converted whole image (native_region = false).
 */
public class NomRunner {
    static int crop(int n) { return Math.min(256, n); }

    static void flatten(Object a, List<Object> leaves) {
        if (a instanceof Object[]) { for (Object o : (Object[]) a) flatten(o, leaves); } else leaves.add(a);
    }

    static double at(Object leaf, int i) {
        if (leaf instanceof byte[]) return ((byte[]) leaf)[i] & 0xff;
        if (leaf instanceof short[]) return ((short[]) leaf)[i];
        if (leaf instanceof int[]) return ((int[]) leaf)[i];
        if (leaf instanceof long[]) return ((long[]) leaf)[i];
        if (leaf instanceof float[]) return ((float[]) leaf)[i];
        return ((double[]) leaf)[i];
    }

    static int len(Object leaf) { return java.lang.reflect.Array.getLength(leaf); }

    /** returns {nx, ny, bitpix, float[]|double[] or null} */
    static Object[] once(String file, int hdun, String op, boolean is64, int plane) throws Exception {
        try (Fits f = new Fits(new File(file))) {
            f.read();
            BasicHDU<?> b = f.getHDU(hdun);
            if (b == null) throw new IllegalArgumentException("no such HDU");
            ImageHDU img;
            boolean compressed = false;
            if (b instanceof CompressedImageHDU) { img = ((CompressedImageHDU) b).asImageHDU(); compressed = true; }
            else if (b instanceof ImageHDU) img = (ImageHDU) b;
            else throw new IllegalArgumentException("not an image HDU");
            Header h = img.getHeader();
            int[] axes = img.getAxes(); // C order: slowest first
            if (axes == null || axes.length == 0) throw new IllegalArgumentException("no pixels");
            int nx = axes[axes.length - 1], ny = axes.length > 1 ? axes[axes.length - 2] : 1;
            int bitpix = h.getIntValue("BITPIX", 0);
            if (op.equals("header")) return new Object[]{nx, ny, bitpix, null, Boolean.TRUE};
            boolean scaled = h.getDoubleValue("BSCALE", 1.0) != 1.0 || h.getDoubleValue("BZERO", 0.0) != 0.0 || h.containsKey("BLANK") || h.containsKey("ZBLANK");
            Object data;
            boolean native_region = !compressed && !scaled;
            boolean cutHere = false;
            if (op.equals("center") && native_region) {
                int w = crop(nx), hh = crop(ny), x0 = (nx - w) / 2, y0 = (ny - hh) / 2;
                int[] corner = new int[axes.length], size = new int[axes.length];
                java.util.Arrays.fill(size, 1);
                corner[axes.length - 1] = x0; size[axes.length - 1] = w;
                corner[axes.length - 2] = y0; size[axes.length - 2] = hh;
                if (axes.length > 2) corner[axes.length - 3] = Math.max(plane, 0);
                data = img.getTiler().getTile(corner, size); // stored numbers; only widened below
            } else {
                data = img.getData().convertTo(is64 ? double.class : float.class).getKernel(); // physical values
                cutHere = op.equals("center");
            }
            List<Object> leaves = new ArrayList<>();
            flatten(data, leaves);
            // a cube: take the plane
            if (axes.length > 2 && !(op.equals("center") && native_region)) {
                int p = Math.max(plane, 0);
                leaves = leaves.subList(p * ny, (p + 1) * ny);
            }
            if (op.equals("center") && native_region && axes.length > 2) { /* the tile is one plane already */ }
            int total = 0;
            for (Object l : leaves) total += len(l);
            Object out;
            if (is64) { double[] o = new double[total]; int k = 0; for (Object l : leaves) { int n = len(l); for (int i = 0; i < n; i++) o[k++] = at(l, i); } out = o; }
            else { float[] o = new float[total]; int k = 0; for (Object l : leaves) { int n = len(l); for (int i = 0; i < n; i++) o[k++] = (float) at(l, i); } out = o; }
            if (cutHere) { // cut by the harness
                int w = crop(nx), hh = crop(ny), x0 = (nx - w) / 2, y0 = (ny - hh) / 2;
                if (is64) { double[] all = (double[]) out, o = new double[w * hh]; for (int y = 0; y < hh; y++) System.arraycopy(all, (y0 + y) * nx + x0, o, y * w, w); out = o; }
                else { float[] all = (float[]) out, o = new float[w * hh]; for (int y = 0; y < hh; y++) System.arraycopy(all, (y0 + y) * nx + x0, o, y * w, w); out = o; }
            }
            return new Object[]{nx, ny, bitpix, out, native_region};
        }
    }

    public static void main(String[] v) throws Exception {
        String file = v[0]; int hdu = Integer.parseInt(v[1]); String op = v[2]; boolean is64 = v[3].equals("f64");
        int reps = Integer.parseInt(v[4]), warm = Integer.parseInt(v[5]);
        int plane = v.length > 6 && !v[6].equals("-") ? Integer.parseInt(v[6]) : -1;
        String dump = v.length > 7 ? v[7] : null;
        List<Long> times = new ArrayList<>();
        Object[] last = null; String err = null; String status = "ok";
        for (int i = 0; i < warm + reps; i++) {
            long t = System.nanoTime();
            try { last = once(file, hdu, op, is64, plane); }
            catch (UnsupportedOperationException e) { err = e.getMessage(); status = "unsupported"; break; }
            catch (Throwable e) { err = e.getClass().getSimpleName() + ": " + e.getMessage(); status = "error"; break; }
            long dt = System.nanoTime() - t;
            if (i >= warm) times.add(dt);
        }
        String ver = "nom-tam-fits 1.23.1, " + System.getProperty("java.vm.name") + " " + System.getProperty("java.version");
        StringBuilder sb = new StringBuilder();
        sb.append("{\"engine\":\"nom-tam-fits\",\"version\":\"").append(ver).append("\",\"op\":\"").append(op).append("\",");
        if (err != null) {
            sb.append("\"status\":\"").append(status).append("\",\"msg\":\"").append(err.replace("\"", "'").replace("\n", " ")).append("\",\"times_ns\":[]}");
        } else {
            double sum = 0; long nan = 0, n = 0;
            Object px = last[3];
            if (px != null) {
                if (is64) { for (double d : (double[]) px) { n++; if (Double.isNaN(d)) nan++; else if (!Double.isInfinite(d)) sum += d; } }
                else { for (float d : (float[]) px) { n++; if (Float.isNaN(d)) nan++; else if (!Float.isInfinite(d)) sum += d; } }
                if (dump != null) {
                    ByteBuffer bb = ByteBuffer.allocate((int) n * (is64 ? 8 : 4)).order(ByteOrder.LITTLE_ENDIAN);
                    if (is64) bb.asDoubleBuffer().put((double[]) px); else bb.asFloatBuffer().put((float[]) px);
                    try (FileOutputStream fo = new FileOutputStream(dump)) { fo.write(bb.array()); }
                }
            }
            sb.append("\"status\":\"ok\",\"nx\":").append(last[0]).append(",\"ny\":").append(last[1]).append(",\"bitpix\":").append(last[2])
              .append(",\"n\":").append(n).append(",\"nan\":").append(nan).append(",\"sum\":").append(sum).append(",\"native_region\":").append(last[4]).append(",\"times_ns\":").append(times).append("}");
        }
        System.out.println(sb.toString());
    }
}
