package ws

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/auth"
	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/config"
	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/protocol"
	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/registry"
	"github.com/coder/websocket"
)

func dialTestWS(t *testing.T, baseURL string) *websocket.Conn {
	t.Helper()
	wsURL := "ws" + strings.TrimPrefix(baseURL, "http") + "/ws"
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	conn, _, err := websocket.Dial(ctx, wsURL, nil)
	if err != nil {
		t.Fatalf("websocket.Dial failed: %v", err)
	}
	return conn
}

func sendMsg(t *testing.T, conn *websocket.Conn, msgType, reqID, sessionID string, payload any) {
	t.Helper()
	msg, err := protocol.NewMessage(msgType, reqID, sessionID, payload)
	if err != nil {
		t.Fatalf("NewMessage failed: %v", err)
	}
	b, _ := json.Marshal(msg)
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	if err := conn.Write(ctx, websocket.MessageText, b); err != nil {
		t.Fatalf("Write failed: %v", err)
	}
}

func readMsg(t *testing.T, conn *websocket.Conn) protocol.Message {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	_, b, err := conn.Read(ctx)
	if err != nil {
		t.Fatalf("Read failed: %v", err)
	}
	var msg protocol.Message
	if err := json.Unmarshal(b, &msg); err != nil {
		t.Fatalf("Unmarshal failed: %v", err)
	}
	return msg
}

func TestEndToEndZKSignalingEightTypesAndOriginGuard(t *testing.T) {
	cfg := config.Config{
		AllowPublicList:   false,
		HeartbeatInterval: 15 * time.Second,
		HeartbeatTimeout:  45 * time.Second,
		SweepInterval:     5 * time.Second,
		SessionTTL:        3600 * time.Second,
		TurnCredTTL:       3600 * time.Second,
		MaxAuthPerMin:     30,
		MaxQueryPerMin:    30,
		MaxMessageBytes:   256 * 1024,
		MaxMessageSkew:    300 * time.Second,
		StunURLs:          []string{"stun:127.0.0.1:3478"},
		TurnURLs:          []string{"turn:127.0.0.1:3478?transport=udp", "turn:127.0.0.1:3478?transport=tcp"},
		TurnStaticSecret:  "ephemeral-turn-secret-key",
	}

	authSvc, err := auth.NewService(
		cfg.StunURLs, cfg.TurnURLs, "", "", cfg.TurnStaticSecret,
		cfg.TurnCredTTL, cfg.MaxAuthPerMin, cfg.MaxQueryPerMin,
	)
	if err != nil {
		t.Fatalf("NewService failed: %v", err)
	}
	reg := registry.NewMemoryRegistry()
	srv := NewServer(cfg, authSvc, reg, nil)

	httpSrv := httptest.NewServer(srv.Handler())
	defer httpSrv.Close()

	// Cross-origin browser request MUST be rejected
	evilCtx, evilCancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer evilCancel()
	if _, resp, dialErr := websocket.Dial(evilCtx, "ws"+strings.TrimPrefix(httpSrv.URL, "http")+"/ws", &websocket.DialOptions{
		HTTPHeader: http.Header{"Origin": []string{"https://evil.example"}},
	}); dialErr == nil || (resp != nil && resp.StatusCode != http.StatusForbidden) {
		t.Fatalf("expected 403 rejecting cross-origin WS, err=%v resp=%v", dialErr, resp)
	}

	pcConn := dialTestWS(t, httpSrv.URL)
	defer pcConn.Close(websocket.StatusNormalClosure, "")
	appConn := dialTestWS(t, httpSrv.URL)
	defer appConn.Close(websocket.StatusNormalClosure, "")

	// 1. PC registers in Zero-Knowledge mode (NO plaintext secret uploaded)
	sendMsg(t, pcConn, protocol.TypeRegister, "r1", "", protocol.RegisterRequest{
		DeviceID:            "pc-win-01",
		PwdSaltHex:          "0102030405060708090a0b0c0d0e0f10",
		IdentityPubKeyB64:   "edPubB64==",
		IdentityFingerprint: "fp-sha256-01",
		DeviceName:          "WORKSTATION",
		OS:                  "Windows 11",
		Resolution:          "2560x1440",
		ScaleFactor:         1.25,
		Codecs:              []string{"H265", "H264"},
	})
	regMsg := readMsg(t, pcConn)
	var regResp protocol.RegisterResponse
	_ = json.Unmarshal(regMsg.Payload, &regResp)
	if !regResp.OK || regResp.DeviceID != "pc-win-01" {
		t.Fatalf("register failed: %+v", regResp)
	}

	// 2. Heartbeat keeps device alive
	sendMsg(t, pcConn, protocol.TypeHeartbeat, "hb1", "", protocol.HeartbeatPayload{
		DeviceID: "pc-win-01",
		Seq:      1,
	})
	hbMsg := readMsg(t, pcConn)
	var hbAck protocol.HeartbeatAckPayload
	_ = json.Unmarshal(hbMsg.Payload, &hbAck)
	if !hbAck.OK || hbAck.Seq != 1 {
		t.Fatalf("heartbeat failed: %+v", hbAck)
	}

	// 3. Wildcard query redacted when AllowPublicList=false; exact lookup returns salt + nonce
	sendMsg(t, appConn, protocol.TypeQuery, "q0", "", protocol.QueryRequest{})
	qWild := readMsg(t, appConn)
	var qWildResp protocol.QueryResponse
	_ = json.Unmarshal(qWild.Payload, &qWildResp)
	if len(qWildResp.Devices) != 0 {
		t.Fatalf("expected empty list on unauth wildcard query, got %+v", qWildResp)
	}

	sendMsg(t, appConn, protocol.TypeQuery, "q1", "", protocol.QueryRequest{DeviceID: "pc-win-01"})
	qMsg := readMsg(t, appConn)
	var qResp protocol.QueryResponse
	_ = json.Unmarshal(qMsg.Payload, &qResp)
	if len(qResp.Devices) != 1 || qResp.Devices[0].ChallengeNonce == "" || qResp.Devices[0].IdentityFingerprint != "fp-sha256-01" {
		t.Fatalf("exact query returned unexpected challenge: %+v", qResp)
	}
	nonce := qResp.Devices[0].ChallengeNonce

	// 4. Unauthenticated offer MUST be rejected
	sendMsg(t, appConn, protocol.TypeOffer, "o0", "fake-sess", protocol.SDPPayload{
		SessionToken: "bad-token",
		SDP:          "v=0...",
	})
	rejMsg := readMsg(t, appConn)
	if rejMsg.Type != protocol.TypeDisconnect {
		t.Fatalf("expected disconnect rejection on unauth offer, got %s", rejMsg.Type)
	}

	// 5. ZK auth challenge forwarded to PC -> PC verifies proof -> Server delivers host_proof + ephemeral TURN creds
	sendMsg(t, appConn, protocol.TypeAuth, "a1", "", protocol.AuthRequest{
		DeviceID:       "pc-win-01",
		NonceHex:       nonce,
		ClientProofHex: "deadbeef",
		SessionReqID:   "a1",
		ClientID:       "android_1",
		ClientName:     "Pixel 9",
	})
	pcReadyMsg := readMsg(t, pcConn)
	var readyNotice protocol.PeerReadyNotice
	_ = json.Unmarshal(pcReadyMsg.Payload, &readyNotice)
	if !readyNotice.AuthVerifying || readyNotice.NonceHex != nonce || readyNotice.ClientProofHex != "deadbeef" {
		t.Fatalf("expected AuthVerifying PeerReadyNotice on PC, got %+v", readyNotice)
	}

	accepted := true
	sendMsg(t, pcConn, protocol.TypeAuth, pcReadyMsg.RequestID, readyNotice.SessionID, protocol.AuthRequest{
		HostConfirm:  &accepted,
		SessionID:    readyNotice.SessionID,
		HostProofHex: "cafebabe",
		NonceHex:     nonce,
	})

	appAuthMsg := readMsg(t, appConn)
	var authResp protocol.AuthResponse
	_ = json.Unmarshal(appAuthMsg.Payload, &authResp)
	if !authResp.OK || authResp.HostProofHex != "cafebabe" || authResp.IdentityFingerprint != "fp-sha256-01" || len(authResp.IceServers) != 2 {
		t.Fatalf("unexpected ZK auth response: %+v", authResp)
	}

	// Replaying the same nonce MUST fail immediately
	sendMsg(t, appConn, protocol.TypeAuth, "a_replay", "", protocol.AuthRequest{
		DeviceID:       "pc-win-01",
		NonceHex:       nonce,
		ClientProofHex: "deadbeef",
		SessionReqID:   "a_replay",
		ClientID:       "android_1",
	})
	replayMsg := readMsg(t, appConn)
	var replayResp protocol.AuthResponse
	_ = json.Unmarshal(replayMsg.Payload, &replayResp)
	if replayResp.OK {
		t.Fatal("replayed nonce MUST be rejected")
	}

	// 6. Offer / Answer / ICE Candidate forwarding
	sendMsg(t, appConn, protocol.TypeOffer, "o1", authResp.SessionID, protocol.SDPPayload{
		SessionToken: authResp.SessionToken,
		SDP:          "offer-sdp",
	})
	pcOffer := readMsg(t, pcConn)
	if pcOffer.Type != protocol.TypeOffer || pcOffer.SessionID != authResp.SessionID {
		t.Fatalf("expected offer forwarded to PC, got %+v", pcOffer)
	}

	sendMsg(t, pcConn, protocol.TypeAnswer, "ans1", authResp.SessionID, protocol.SDPPayload{
		SessionToken: authResp.SessionToken,
		SDP:          "answer-sdp",
	})
	appAns := readMsg(t, appConn)
	if appAns.Type != protocol.TypeAnswer {
		t.Fatalf("expected answer forwarded to App, got %+v", appAns)
	}

	sendMsg(t, appConn, protocol.TypeIceCandidate, "ice1", authResp.SessionID, protocol.IceCandidatePayload{
		SessionToken:  authResp.SessionToken,
		Candidate:     "candidate:1 1 udp 2122260223 192.168.1.20 54321 typ host",
		SdpMid:        "0",
		SdpMLineIndex: 0,
	})
	pcIce := readMsg(t, pcConn)
	if pcIce.Type != protocol.TypeIceCandidate {
		t.Fatalf("expected ice_candidate forwarded to PC, got %+v", pcIce)
	}

	// 7. Disconnect notifies peer
	sendMsg(t, appConn, protocol.TypeDisconnect, "d1", authResp.SessionID, protocol.DisconnectPayload{
		Reason: "USER_HANGUP",
	})
	pcDisc := readMsg(t, pcConn)
	if pcDisc.Type != protocol.TypeDisconnect {
		t.Fatalf("expected disconnect on PC, got %s", pcDisc.Type)
	}
}
