//go:build !darwin

package main

func startFinder(*engine) (func(), error) { return func() {}, nil }
