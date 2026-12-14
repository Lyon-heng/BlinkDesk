package auth

import (
	"crypto/hmac"
	"crypto/sha1"
	"encoding/base64"
	"strings"
	"testing"
	"time"
)

func TestHashAndVerifyDeviceSecret(t *testing.T) {
	salt, digest, err := HashDeviceSecret("MySecret#2026")
	if err != nil {
		t.Fatalf("HashDeviceSecret failed: %v", err)
	}
	if !VerifyDeviceSecret("MySecret#2026", salt[:], digest[:]) {
		t.Fatal("expected valid secret to verify")
	}
	if VerifyDeviceSecret("WrongSecret", salt[:], digest[:]) {
		t.Fatal("expected wrong secret to fail verification")
	}
}

func TestEphemeralTurnRestCredentialsAndSingleUseNonce(t *testing.T) {
	svc, err := NewService(
		[]string{"stun:1.2.3.4:3478"},
		[]string{"turn:1.2.3.4:3478?transport=udp"},
		"",
		"",
		"coturn-shared-hmac-secret",
		time.Hour,
		2,
		5,
	)
	if err != nil {
		t.Fatalf("NewService failed: %v", err)
	}

	now := time.Unix(1795660000, 0)
	svc.nowFn = func() time.Time { return now }

	servers := svc.IceServers("sess_abc")
	if len(servers) != 2 || !strings.HasSuffix(servers[1].Username, ":sess_abc") {
		t.Fatalf("unexpected ephemeral IceServers: %+v", servers)
	}
	mac := hmac.New(sha1.New, []byte("coturn-shared-hmac-secret"))
	_, _ = mac.Write([]byte(servers[1].Username))
	expectedCred := base64.StdEncoding.EncodeToString(mac.Sum(nil))
	if servers[1].Credential != expectedCred {
		t.Fatalf("TURN REST HMAC mismatch: got %q want %q", servers[1].Credential, expectedCred)
	}

	// Single-use nonce enforcement
	nonce, err := svc.IssueNonce("conn_1", "dev_1")
	if err != nil {
		t.Fatalf("IssueNonce failed: %v", err)
	}
	if svc.ConsumeNonce(nonce, "conn_other", "dev_1") {
		t.Fatal("wrong connID must not consume nonce")
	}
	// Re-issue for valid consume + replay check
	nonce2, _ := svc.IssueNonce("conn_1", "dev_1")
	if !svc.ConsumeNonce(nonce2, "conn_1", "dev_1") {
		t.Fatal("valid nonce should succeed first time")
	}
	if svc.ConsumeNonce(nonce2, "conn_1", "dev_1") {
		t.Fatal("replayed nonce must fail second time")
	}

	// Sliding window rate limits
	if !svc.AllowAuthAttempt("10.0.0.2") || !svc.AllowAuthAttempt("10.0.0.2") {
		t.Fatal("first 2 attempts should be allowed")
	}
	if svc.AllowAuthAttempt("10.0.0.2") {
		t.Fatal("3rd attempt should be rate limited")
	}
}
