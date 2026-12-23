package main

import "fmt"

func small(items []uint32, limit uint32) []uint32 {
	kept := []uint32{}
	for _, x := range items {
		if x <= limit {
			kept = append(kept, x)
		}
	}
	return kept
}

func find(items []uint32, key uint32) int {
	i := 0
	for i < len(items) {
		if items[i] == key {
			return i
		}
		i += 2
	}
	return -1
}

func main() {
	fmt.Println("small below 5:", small([]uint32{3, 5, 9}, 5))
	fmt.Println("find 7:", find([]uint32{4, 7, 9}, 7))
}
