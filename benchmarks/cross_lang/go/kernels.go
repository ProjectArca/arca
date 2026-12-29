package main

import "C"

//export go_sieve
func go_sieve(seed C.ulonglong) C.ulonglong {
	s := uint64(seed)
	n := int(32768 + (s & 32767))
	end := (n + 1) >> 1
	var a [32768]uint8
	for p := 3; p*p <= n; p += 2 {
		if a[p>>1] == 0 {
			for j := (p * p) >> 1; j < end; j += p {
				a[j] = 1
			}
		}
	}
	var marked uint64
	for i := 0; i < end; i++ {
		marked += uint64(a[i])
	}
	return C.ulonglong(uint64(end) - marked)
}

//export go_heapsort
func go_heapsort(seed C.ulonglong) C.ulonglong {
	var a [2048]uint32
	state := uint64(seed)
	for i := 0; i < 2048; i++ {
		state = state*6364136223846793005 + 1442695040888963407
		a[i] = uint32(state >> 32)
	}
	start := 1024
	end := 2048
	for end > 1 {
		var v uint32
		if start > 0 {
			start--
			v = a[start]
		} else {
			end--
			v = a[end]
			a[end] = a[0]
		}
		i := start
		for 2*i+1 < end {
			j := 2*i + 1
			if j+1 < end && a[j] < a[j+1] {
				j++
			}
			if v >= a[j] {
				break
			}
			a[i] = a[j]
			i = j
		}
		a[i] = v
	}
	var sum uint64
	for i := 0; i < 2048; i++ {
		sum += uint64(i+1) * uint64(a[i])
	}
	return C.ulonglong(sum)
}

const queenMask uint64 = 1023

func placeQueens(cols, left, right, free uint64, rows uint32) uint64 {
	if rows == 1 {
		if free != 0 {
			return 1
		}
		return 0
	}
	var total uint64
	for free != 0 {
		b := free & -free
		free &= free - 1
		c := cols | b
		l := (left | b) << 1
		r := (right | b) >> 1
		total += placeQueens(c, l, r, queenMask&^(c|l|r), rows-1)
	}
	return total
}

//export go_queens
func go_queens(seed C.ulonglong) C.ulonglong {
	s := uint64(seed)
	return C.ulonglong(placeQueens(0, 0, 0, queenMask^(1<<(s%10)), 10))
}

//export go_collatz
func go_collatz(seed C.ulonglong) C.ulonglong {
	s := uint64(seed)
	first := uint32(s%1000) + 1
	var steps uint64
	for start := first; start < first+10000; start++ {
		x := start
		for x > 1 {
			if x&1 != 0 {
				x = 3*x + 1
			} else {
				x >>= 1
			}
			steps++
		}
	}
	return C.ulonglong(steps)
}

//export go_matrix
func go_matrix(seed C.ulonglong) C.ulonglong {
	var a [4096]uint32
	var b [4096]uint32
	var c [4096]uint32
	s := uint32(seed)
	for i := 0; i < 4096; i++ {
		s = s*1664525 + 1013904223
		a[i] = s >> 24
	}
	for i := 0; i < 4096; i++ {
		s = s*1664525 + 1013904223
		b[i] = s >> 24
	}
	for i := 0; i < 64; i++ {
		row := i * 64
		for k := 0; k < 64; k++ {
			v := a[row+k]
			brow := k * 64
			for j := 0; j < 64; j++ {
				c[row+j] += v * b[brow+j]
			}
		}
	}
	var sum uint64
	for i := 0; i < 4096; i++ {
		sum += uint64(c[i]) * uint64(i+1)
	}
	return C.ulonglong(sum)
}

//export go_mandel
func go_mandel(seed C.ulonglong) C.ulonglong {
	s := uint64(seed)
	x0 := -2.125 + float64(s&255)/1024.0
	y0 := -1.1875 + float64((s>>8)&255)/2048.0
	var total uint64
	for row := 0; row < 192; row++ {
		cy := y0 + float64(row)*(3.0/256.0)
		for col := 0; col < 256; col++ {
			cx := x0 + float64(col)*(3.0/256.0)
			x := 0.0
			y := 0.0
			for iter := 0; iter < 100; iter++ {
				xx := x * x
				yy := y * y
				if xx+yy > 4.0 {
					break
				}
				xy := x * y
				x = (xx - yy) + cx
				y = (xy + xy) + cy
				total++
			}
		}
	}
	return C.ulonglong(total)
}

func main() {}
