package ws

import (
	"context"
	"encoding/json"
	"errors"
	"time"

	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/protocol"
	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/registry"
	"github.com/coder/websocket"
)

func (s *Server) dispatch(ctx context.Context, entry *connEntry, msg protocol.Message) {
	switch msg.Type {
	case protocol.TypeRegister:
		s.handleRegister(ctx, entry, msg)
	case protocol.TypeQuery:
		s.handleQuery(ctx, entry, msg)
	case protocol.TypeAuth:
		s.handleAuth(ctx, entry, msg)
	case protocol.TypeOffer:
		s.handleSDPForward(ctx, entry, msg, protocol.TypeOffer)
	case protocol.TypeAnswer:
		s.handleSDPForward(ctx, entry, msg, protocol.TypeAnswer)
	case protocol.TypeIceCandidate:
		s.handleIceCandidate(ctx, entry, msg)
	case protocol.TypeHeartbeat:
		s.handleHeartbeat(ctx, entry, msg)
	case protocol.TypeDisconnect:
		s.handleDisconnect(ctx, entry, msg)
	default:
		s.sendToEntry(entry, protocol.TypeDisconnect, msg.RequestID, msg.SessionID, protocol.DisconnectPayload{
			Reason: "UNKNOWN_MESSAGE_TYPE",
			Error:  "allowed types: register, query, auth, offer, answer, ice_candidate, heartbeat, disconnect",
		})
	}
}

func (s *Server) handleRegister(ctx context.Context, entry *connEntry, msg protocol.Message) {
	var req protocol.RegisterRequest
	if err := json.Unmarshal(msg.Payload, &req); err != nil {
		s.sendToEntry(entry, protocol.TypeRegister, msg.RequestID, "", protocol.RegisterResponse{
			OK:    false,
			Error: "malformed register payload",
		})
		return
	}
	if err := s.reg.RegisterDevice(ctx, req, entry.id); err != nil {
		s.sendToEntry(entry, protocol.TypeRegister, msg.RequestID, "", protocol.RegisterResponse{
			OK:    false,
			Error: err.Error(),
		})
		return
	}

	entry.role = "host"
	entry.deviceID = req.DeviceID
	s.logger.Info("PC host registered",
		"device_id", req.DeviceID,
		"pair_code", req.PairCode,
		"device_name", req.DeviceName,
		"zk_mode", req.PwdSaltHex != "",
		"identity_fp", req.IdentityFingerprint,
	)

	s.sendToEntry(entry, protocol.TypeRegister, msg.RequestID, "", protocol.RegisterResponse{
		OK:                   true,
		DeviceID:             req.DeviceID,
		PairCode:             req.PairCode,
		HeartbeatIntervalSec: int(s.cfg.HeartbeatInterval.Seconds()),
		HeartbeatTimeoutSec:  int(s.cfg.HeartbeatTimeout.Seconds()),
	})
}

func (s *Server) handleQuery(ctx context.Context, entry *connEntry, msg protocol.Message) {
	if !s.authSvc.AllowQueryAttempt(entry.remoteIP) {
		s.sendToEntry(entry, protocol.TypeQuery, msg.RequestID, "", protocol.QueryResponse{Devices: nil})
		return
	}
	var req protocol.QueryRequest
	if len(msg.Payload) > 0 {
		_ = json.Unmarshal(msg.Payload, &req)
	}
	devices := s.reg.QueryDevices(ctx, req.DeviceID, s.cfg.AllowPublicList)
	if req.DeviceID != "" && len(devices) == 1 && devices[0].AuthMode == "zk_argon2id" {
		if nonce, err := s.authSvc.IssueNonce(entry.id, devices[0].DeviceID); err == nil {
			devices[0].ChallengeNonce = nonce
		}
	}
	s.sendToEntry(entry, protocol.TypeQuery, msg.RequestID, "", protocol.QueryResponse{
		Devices: devices,
	})
}

func (s *Server) handleAuth(ctx context.Context, entry *connEntry, msg protocol.Message) {
	var req protocol.AuthRequest
	if err := json.Unmarshal(msg.Payload, &req); err != nil {
		s.sendToEntry(entry, protocol.TypeAuth, msg.RequestID, "", protocol.AuthResponse{
			OK:    false,
			Error: "malformed auth payload",
		})
		return
	}

	// Host confirmation callback completing ZK session verification
	if req.HostConfirm != nil {
		s.handleHostZKConfirm(ctx, entry, msg, req)
		return
	}

	rateKey := entry.remoteIP + "|" + req.DeviceID
	if !s.authSvc.AllowAuthAttempt(entry.remoteIP) || !s.authSvc.AllowAuthAttempt(rateKey) {
		s.sendToEntry(entry, protocol.TypeAuth, msg.RequestID, "", protocol.AuthResponse{
			OK:    false,
			Error: "too many auth attempts, retry later",
		})
		return
	}

	if req.DeviceID == "" {
		s.sendToEntry(entry, protocol.TypeAuth, msg.RequestID, "", protocol.AuthResponse{
			OK:    false,
			Error: "device_id is required",
		})
		return
	}
	req.DeviceID = s.reg.ResolveDeviceID(ctx, req.DeviceID)

	sessionID, err := s.authSvc.NewID("sess")
	if err != nil {
		return
	}
	token, err := s.authSvc.NewSessionToken()
	if err != nil {
		return
	}

	// Path 1: End-to-End Zero-Knowledge Challenge-Response (server NEVER receives password/hash)
	if req.ClientProofHex != "" && req.NonceHex != "" {
		if !s.authSvc.ConsumeNonce(req.NonceHex, entry.id, req.DeviceID) {
			s.sendToEntry(entry, protocol.TypeAuth, msg.RequestID, "", protocol.AuthResponse{
				OK:    false,
				Error: "invalid or expired challenge nonce; re-query device before connecting",
			})
			return
		}
		sessReqID := req.SessionReqID
		if sessReqID == "" {
			sessReqID = msg.RequestID
		}
		sess, _, err := s.reg.CreatePendingZKSession(
			ctx,
			req.DeviceID,
			req.ClientID,
			entry.id,
			sessionID,
			token,
			msg.RequestID,
			s.cfg.SessionTTL,
		)
		if err != nil {
			s.sendAuthError(entry, msg.RequestID, req.DeviceID, err)
			return
		}
		entry.role = "client"
		iceServers := s.authSvc.IceServers(sess.SessionID)

		// Ask PC Host to verify client_proof_hex locally against Argon2id verifying key
		s.sendToConnID(sess.HostConnID, protocol.TypeAuth, msg.RequestID, sess.SessionID, protocol.PeerReadyNotice{
			OK:             true,
			SessionID:      sess.SessionID,
			SessionToken:   sess.SessionToken,
			ClientID:       req.ClientID,
			ClientName:     req.ClientName,
			AuthVerifying:  true,
			NonceHex:       req.NonceHex,
			ClientProofHex: req.ClientProofHex,
			SessionReqID:   sessReqID,
			IceServers:     iceServers,
		})
		return
	}

	// Path 2: Legacy password verification (only if host didn't register in ZK mode)
	if req.Password == "" {
		s.sendToEntry(entry, protocol.TypeAuth, msg.RequestID, "", protocol.AuthResponse{
			OK:    false,
			Error: "zk proof (nonce_hex + client_proof_hex) or password required",
		})
		return
	}

	sess, err := s.reg.AuthenticateAndCreateSession(
		ctx,
		req.DeviceID,
		req.Password,
		req.ClientID,
		entry.id,
		sessionID,
		token,
		s.cfg.SessionTTL,
	)
	if err != nil {
		s.sendAuthError(entry, msg.RequestID, req.DeviceID, err)
		return
	}

	entry.role = "client"
	iceServers := s.authSvc.IceServers(sess.SessionID)
	s.logger.Info("controller authenticated (legacy)", "session_id", sess.SessionID, "device_id", req.DeviceID, "client_id", req.ClientID)

	s.sendToEntry(entry, protocol.TypeAuth, msg.RequestID, sess.SessionID, protocol.AuthResponse{
		OK:           true,
		SessionID:    sess.SessionID,
		SessionToken: sess.SessionToken,
		DeviceID:     req.DeviceID,
		IceServers:   iceServers,
	})

	s.sendToConnID(sess.HostConnID, protocol.TypeAuth, "", sess.SessionID, protocol.PeerReadyNotice{
		OK:           true,
		SessionID:    sess.SessionID,
		SessionToken: sess.SessionToken,
		ClientID:     req.ClientID,
		ClientName:   req.ClientName,
		IceServers:   iceServers,
	})
}

func (s *Server) handleHostZKConfirm(ctx context.Context, entry *connEntry, msg protocol.Message, req protocol.AuthRequest) {
	sid := req.SessionID
	if sid == "" {
		sid = msg.SessionID
	}
	accepted := *req.HostConfirm
	sess, dev, err := s.reg.CompleteZKSession(ctx, sid, entry.id, accepted)
	if err != nil {
		return
	}
	if !accepted || dev == nil {
		errText := req.Error
		if errText == "" {
			errText = "host rejected invalid zero-knowledge proof"
		}
		s.logger.Warn("controller ZK proof rejected by host", "session_id", sess.SessionID, "device_id", sess.DeviceID, "reason", errText)
		s.sendToConnID(sess.ClientConnID, protocol.TypeAuth, sess.ControllerReqID, sess.SessionID, protocol.AuthResponse{
			OK:       false,
			DeviceID: sess.DeviceID,
			Error:    errText,
		})
		return
	}

	iceServers := s.authSvc.IceServers(sess.SessionID)
	s.logger.Info("controller authenticated (ZK mutual proof)", "session_id", sess.SessionID, "device_id", sess.DeviceID, "client_id", sess.ClientID)
	s.sendToConnID(sess.ClientConnID, protocol.TypeAuth, sess.ControllerReqID, sess.SessionID, protocol.AuthResponse{
		OK:                  true,
		SessionID:           sess.SessionID,
		SessionToken:        sess.SessionToken,
		DeviceID:            sess.DeviceID,
		HostProofHex:        req.HostProofHex,
		NonceHex:            req.NonceHex,
		IdentityPubKeyB64:   dev.IdentityPubKeyB64,
		IdentityFingerprint: dev.IdentityFingerprint,
		IceServers:          iceServers,
	})
}

func (s *Server) sendAuthError(entry *connEntry, reqID, deviceID string, err error) {
	errMsg := "authentication failed"
	switch {
	case errors.Is(err, registry.ErrDeviceNotFound):
		errMsg = "device offline or not registered"
	case errors.Is(err, registry.ErrDeviceBusy):
		errMsg = "device is busy in another active session"
	case errors.Is(err, registry.ErrInvalidPassword):
		errMsg = "invalid device password"
	}
	s.logger.Warn("controller auth rejected", "device_id", deviceID, "remote_ip", entry.remoteIP, "reason", errMsg)
	s.sendToEntry(entry, protocol.TypeAuth, reqID, "", protocol.AuthResponse{
		OK:    false,
		Error: errMsg,
	})
}

func (s *Server) handleSDPForward(ctx context.Context, entry *connEntry, msg protocol.Message, forwardType string) {
	var payload protocol.SDPPayload
	if err := json.Unmarshal(msg.Payload, &payload); err != nil {
		return
	}
	targetConnID, err := s.reg.AuthorizePeer(ctx, msg.SessionID, payload.SessionToken, entry.id)
	if err != nil {
		s.sendToEntry(entry, protocol.TypeDisconnect, msg.RequestID, msg.SessionID, protocol.DisconnectPayload{
			Reason: "UNAUTHORIZED_SESSION",
			Error:  err.Error(),
		})
		return
	}
	s.sendToConnID(targetConnID, forwardType, msg.RequestID, msg.SessionID, payload)
}

func (s *Server) handleIceCandidate(ctx context.Context, entry *connEntry, msg protocol.Message) {
	var payload protocol.IceCandidatePayload
	if err := json.Unmarshal(msg.Payload, &payload); err != nil {
		return
	}
	targetConnID, err := s.reg.AuthorizePeer(ctx, msg.SessionID, payload.SessionToken, entry.id)
	if err != nil {
		return
	}
	s.sendToConnID(targetConnID, protocol.TypeIceCandidate, msg.RequestID, msg.SessionID, payload)
}

func (s *Server) handleHeartbeat(ctx context.Context, entry *connEntry, msg protocol.Message) {
	var payload protocol.HeartbeatPayload
	if len(msg.Payload) > 0 {
		_ = json.Unmarshal(msg.Payload, &payload)
	}
	known := s.reg.TouchHeartbeat(ctx, entry.id, payload.DeviceID)
	// 同一 device_id 的旧连接被新实例顶替后，旧连接仍是 ESTABLISHED 但已不在注册表里。
	// 此时必须断开它，让被控端走重连并重新 register，否则会出现「被控端在线但手机查不到设备」。
	if entry.role == "host" && !known {
		s.logger.Warn("host heartbeat without registration; closing for re-register", "conn_id", entry.id, "device_id", payload.DeviceID)
		s.sendToEntry(entry, protocol.TypeDisconnect, msg.RequestID, "", protocol.DisconnectPayload{
			Reason: "REGISTER_REQUIRED",
			Error:  "host registration lost; reconnect and register again",
		})
		entry.close(websocket.StatusPolicyViolation, "re-register required")
		return
	}
	s.sendToEntry(entry, protocol.TypeHeartbeat, msg.RequestID, msg.SessionID, protocol.HeartbeatAckPayload{
		OK:           true,
		Seq:          payload.Seq,
		ServerTimeMs: time.Now().UnixMilli(),
	})
}

func (s *Server) handleDisconnect(ctx context.Context, entry *connEntry, msg protocol.Message) {
	var payload protocol.DisconnectPayload
	if len(msg.Payload) > 0 {
		_ = json.Unmarshal(msg.Payload, &payload)
	}
	if msg.SessionID == "" {
		return
	}
	notice, err := s.reg.CloseSession(ctx, msg.SessionID, entry.id)
	if err != nil || notice == nil {
		return
	}
	reason := payload.Reason
	if reason == "" {
		reason = notice.Reason
	}
	s.sendToConnID(notice.TargetConnID, protocol.TypeDisconnect, msg.RequestID, msg.SessionID, protocol.DisconnectPayload{
		Reason: reason,
	})
}
