// astrogo/fitsio (pure Go) in the common protocol of the readers study:
//   gorunner FILE HDU OP DTYPE REPS WARMUP [PLANE|-] [DUMP]
// The library returns STORED numbers and reads the whole data unit with one call (no part of an image, no BSCALE,
// BZERO or BLANK, no tile compression, no gzip). The harness only changes the type. What the header asks beyond that
// is reported as "unsupported", never "corrected" here.
package main

import (
	"encoding/binary"
	"fmt"
	"math"
	"os"
	"strconv"
	"strings"
	"time"

	fits "github.com/astrogo/fitsio"
)

type result struct {
	nx, ny, bitpix int
	pix32          []float32
	pix64          []float64
	header         bool
}

type unsupported string

func (u unsupported) Error() string { return string(u) }

func crop(n int) int {
	if n < 256 {
		return n
	}
	return 256
}

func once(file string, hdu int, op string, is64 bool, plane int) (res result, err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("panic: %v", r)
		}
	}()
	fh, err := os.Open(file)
	if err != nil {
		return res, err
	}
	defer fh.Close()
	var magic [2]byte
	fh.Read(magic[:])
	fh.Seek(0, 0)
	if magic[0] == 0x1f && magic[1] == 0x8b {
		return res, unsupported("unsupported: no .fits.gz")
	}
	f, err := fits.Open(fh)
	if err != nil {
		return res, err
	}
	defer f.Close()
	if hdu >= len(f.HDUs()) {
		return res, fmt.Errorf("no such HDU")
	}
	h := f.HDU(hdu)
	img, ok := h.(fits.Image)
	if !ok {
		if h.Header().Get("ZIMAGE") != nil {
			return res, unsupported("unsupported: tile-compressed images are not read (the HDU is a binary table for this library)")
		}
		return res, fmt.Errorf("not an image HDU")
	}
	hd := img.Header()
	axes := hd.Axes()
	if len(axes) == 0 {
		return res, fmt.Errorf("no pixels")
	}
	nx, ny := axes[0], 1
	if len(axes) > 1 {
		ny = axes[1]
	}
	res.nx, res.ny, res.bitpix = nx, ny, hd.Bitpix()
	if op == "header" {
		res.header = true
		return res, nil
	}
	if hd.Get("ZIMAGE") != nil {
		return res, unsupported("unsupported: tile-compressed images are not read")
	}
	if hd.Get("BSCALE") != nil || hd.Get("BZERO") != nil || hd.Get("BLANK") != nil {
		return res, unsupported("unsupported: the library returns stored numbers only (BSCALE, BZERO or BLANK in the header)")
	}
	n := nx * ny
	skip := 0
	if len(axes) > 2 && plane > 0 {
		skip = plane * n
	}
	total := 1
	for _, a := range axes {
		total *= a
	}
	var f32 []float32
	var f64 []float64
	if is64 {
		f64 = make([]float64, total)
	} else {
		f32 = make([]float32, total)
	}
	set := func(i int, v float64) {
		if is64 {
			f64[i] = v
		} else {
			f32[i] = float32(v)
		}
	}
	switch hd.Bitpix() {
	case 8:
		s := make([]byte, total)
		if err = img.Read(&s); err != nil {
			return
		}
		for i, v := range s {
			set(i, float64(v))
		}
	case 16:
		s := make([]int16, total)
		if err = img.Read(&s); err != nil {
			return
		}
		for i, v := range s {
			set(i, float64(v))
		}
	case 32:
		s := make([]int32, total)
		if err = img.Read(&s); err != nil {
			return
		}
		for i, v := range s {
			set(i, float64(v))
		}
	case 64:
		s := make([]int64, total)
		if err = img.Read(&s); err != nil {
			return
		}
		for i, v := range s {
			set(i, float64(v))
		}
	case -32:
		s := make([]float32, total)
		if err = img.Read(&s); err != nil {
			return
		}
		for i, v := range s {
			set(i, float64(v))
		}
	case -64:
		s := make([]float64, total)
		if err = img.Read(&s); err != nil {
			return
		}
		for i, v := range s {
			set(i, v)
		}
	}
	// the plane (cubes) and the crop are cut by the harness
	cutPlane := func(n int) { // keep [skip, skip+n)
		if is64 {
			f64 = f64[skip : skip+n]
		} else {
			f32 = f32[skip : skip+n]
		}
	}
	cutPlane(n)
	if op == "center" {
		w, hh := crop(nx), crop(ny)
		x0, y0 := (nx-w)/2, (ny-hh)/2
		if is64 {
			out := make([]float64, 0, w*hh)
			for y := 0; y < hh; y++ {
				out = append(out, f64[(y0+y)*nx+x0:(y0+y)*nx+x0+w]...)
			}
			f64 = out
		} else {
			out := make([]float32, 0, w*hh)
			for y := 0; y < hh; y++ {
				out = append(out, f32[(y0+y)*nx+x0:(y0+y)*nx+x0+w]...)
			}
			f32 = out
		}
	}
	res.pix32, res.pix64 = f32, f64
	return res, nil
}

func main() {
	v := os.Args
	if len(v) < 7 {
		fmt.Fprintln(os.Stderr, "usage: gorunner FILE HDU OP DTYPE REPS WARMUP [PLANE|-] [DUMP]")
		os.Exit(2)
	}
	file, op, is64 := v[1], v[3], v[4] == "f64"
	hdu, _ := strconv.Atoi(v[2])
	reps, _ := strconv.Atoi(v[5])
	warm, _ := strconv.Atoi(v[6])
	plane := -1
	if len(v) > 7 && v[7] != "-" {
		plane, _ = strconv.Atoi(v[7])
	}
	dump := ""
	if len(v) > 8 {
		dump = v[8]
	}
	var times []int64
	var last result
	var lerr error
	for i := 0; i < warm+reps; i++ {
		t := time.Now()
		last, lerr = once(file, hdu, op, is64, plane)
		dt := time.Since(t).Nanoseconds()
		if lerr != nil {
			break
		}
		if i >= warm {
			times = append(times, dt)
		}
	}
	ver := "astrogo/fitsio v0.3.0, Go 1.25.5"
	if lerr != nil {
		status := "error"
		if _, ok := lerr.(unsupported); ok {
			status = "unsupported"
		}
		msg := strings.NewReplacer("\"", "'", "\n", " ").Replace(lerr.Error())
		fmt.Printf("{\"engine\":\"astrogo-fitsio\",\"version\":\"%s\",\"status\":\"%s\",\"op\":\"%s\",\"msg\":\"%s\",\"times_ns\":[]}\n", ver, status, op, msg)
		return
	}
	var sum float64
	var nan, n int
	add := func(x float64) {
		n++
		if math.IsNaN(x) {
			nan++
		} else if !math.IsInf(x, 0) {
			sum += x
		}
	}
	for _, x := range last.pix32 {
		add(float64(x))
	}
	for _, x := range last.pix64 {
		add(x)
	}
	if dump != "" && !last.header {
		buf := make([]byte, 0)
		if is64 {
			for _, x := range last.pix64 {
				buf = binary.LittleEndian.AppendUint64(buf, math.Float64bits(x))
			}
		} else {
			for _, x := range last.pix32 {
				buf = binary.LittleEndian.AppendUint32(buf, math.Float32bits(x))
			}
		}
		os.WriteFile(dump, buf, 0o644)
	}
	ts := make([]string, len(times))
	for i, t := range times {
		ts[i] = strconv.FormatInt(t, 10)
	}
	fmt.Printf("{\"engine\":\"astrogo-fitsio\",\"version\":\"%s\",\"status\":\"ok\",\"op\":\"%s\",\"nx\":%d,\"ny\":%d,\"bitpix\":%d,\"n\":%d,\"nan\":%d,\"sum\":%e,\"native_region\":false,\"times_ns\":[%s]}\n",
		ver, op, last.nx, last.ny, last.bitpix, n, nan, sum, strings.Join(ts, ","))
}
