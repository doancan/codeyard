package main

import (
	"crypto/x509"
	"errors"
	"testing"
	"time"
)

func TestAliasCANameConstraint(t *testing.T) {
	ca, err := openAliasCA(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	roots := x509.NewCertPool()
	roots.AddCert(ca.cert)
	for _, host := range []string{"api.demo.codeyard.local", "api.localhost", "example.org"} {
		issued, err := ca.issue(host, time.Now())
		if err != nil {
			t.Fatal(err)
		}
		_, err = issued.Leaf.Verify(x509.VerifyOptions{Roots: roots, DNSName: host})
		if host == "api.demo.codeyard.local" {
			if err != nil {
				t.Fatal(err)
			}
		} else {
			var invalid x509.CertificateInvalidError
			if !errors.As(err, &invalid) || invalid.Reason != x509.CANotAuthorizedForThisName {
				t.Fatalf("expected DNS constraint rejection for %s, got %v", host, err)
			}
		}
	}
}
