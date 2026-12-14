package registry

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/protocol"
)

func TestMultiDeviceRegisterQueryZKAndTimeoutSweep(t *testing.T) {
	ctx := context.Background()
	reg := NewMemoryRegistry()
	now := time.Unix(1795660000, 0)
	reg.nowFn = func() time.Time { return now }

	if err := reg.RegisterDevice(ctx, protocol.RegisterRequest{
		DeviceID:            "pc-win-01",
		PairCode:            "X7K2Q9",
		PwdSaltHex:          "00112233445566778899aabbccddeeff",
		IdentityPubKeyB64:   "pubB64==",
		IdentityFingerprint: "fp-01",
		DeviceName:          "OFFICE-PC",
		OS:                  "Windows 11",
		LanIPs:              []string{"192.168.1.50"},
		Resolution:          "3840x2160",
		ScaleFactor:         1.5,
	}, "conn_pc1"); err != nil {
		t.Fatalf("RegisterDevice pc1 failed: %v", err)
	}
	if err := reg.RegisterDevice(ctx, protocol.RegisterRequest{
		DeviceID:   "pc-win-02",
		Secret:     "pass5678",
		DeviceName: "HOME-PC",
		OS:         "Windows 10",
	}, "conn_pc2"); err != nil {
		t.Fatalf("RegisterDevice pc2 failed: %v", err)
	}

	// Public enumeration disabled returns empty unless filtered by exact device_id
	if len(reg.QueryDevices(ctx, "", false)) != 0 {
		t.Fatal("expected redacted empty list when includeList=false")
	}
	exact := reg.QueryDevices(ctx, "pc-win-01", false)
	if len(exact) != 1 || exact[0].PwdSaltHex == "" || exact[0].IdentityFingerprint != "fp-01" || exact[0].PairCode != "x7k2q9" {
		t.Fatalf("unexpected exact query summary: %+v", exact)
	}
	byCode := reg.QueryDevices(ctx, "x7k2q9", false)
	if len(byCode) != 1 || byCode[0].DeviceID != "pc-win-01" {
		t.Fatalf("expected pair code query to resolve pc-win-01, got %+v", byCode)
	}

	// ZK session creation & completion enforces Busy exclusivity
	if _, _, err := reg.CreatePendingZKSession(ctx, "pc-win-01", "app1", "conn_app", "s1", "tok1", "r1", time.Hour); err != nil {
		t.Fatalf("CreatePendingZKSession failed: %v", err)
	}
	if _, _, err := reg.CompleteZKSession(ctx, "s1", "conn_pc1", true); err != nil {
		t.Fatalf("CompleteZKSession failed: %v", err)
	}
	if _, _, err := reg.CreatePendingZKSession(ctx, "pc-win-01", "app2", "conn_app2", "s2", "tok2", "r2", time.Hour); !errors.Is(err, ErrDeviceBusy) {
		t.Fatalf("expected ErrDeviceBusy on busy device, got %v", err)
	}

	target, err := reg.AuthorizePeer(ctx, "s1", "tok1", "conn_app")
	if err != nil || target != "conn_pc1" {
		t.Fatalf("expected target conn_pc1, got %s err=%v", target, err)
	}
	if _, err := reg.AuthorizePeer(ctx, "s1", "bad-token", "conn_app"); !errors.Is(err, ErrUnauthorizedPeer) {
		t.Fatalf("expected ErrUnauthorizedPeer, got %v", err)
	}

	// Advance clock by 30s and touch heartbeat ONLY on pc2 -> pc1 should time out at +46s
	now = now.Add(30 * time.Second)
	reg.TouchHeartbeat(ctx, "conn_pc2", "pc-win-02")

	now = now.Add(16 * time.Second)
	expired, notices := reg.SweepTimedOutDevices(ctx, 45*time.Second)
	if len(expired) != 1 || expired[0] != "conn_pc1" {
		t.Fatalf("expected conn_pc1 expired, got %+v", expired)
	}
	if len(notices) != 1 || notices[0].TargetConnID != "conn_app" || notices[0].Reason != "HEARTBEAT_TIMEOUT" {
		t.Fatalf("expected HEARTBEAT_TIMEOUT notice to conn_app, got %+v", notices)
	}

	remaining := reg.QueryDevices(ctx, "", true)
	if len(remaining) != 1 || remaining[0].DeviceID != "pc-win-02" {
		t.Fatalf("expected only pc-win-02 online, got %+v", remaining)
	}
}
