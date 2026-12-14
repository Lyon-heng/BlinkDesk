package registry

import (
	"context"
	"crypto/subtle"
	"errors"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/auth"
	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/protocol"
)

var (
	ErrDeviceNotFound   = errors.New("device offline or not registered")
	ErrDeviceBusy       = errors.New("device is busy in another active session")
	ErrInvalidPassword  = errors.New("invalid device password")
	ErrSessionNotFound  = errors.New("session not found or expired")
	ErrUnauthorizedPeer = errors.New("unauthorized session token or peer")
)

type DeviceEntry struct {
	DeviceID            string
	PairCode            string
	DeviceName          string
	OS                  string
	Resolution          string
	ScaleFactor         float32
	Codecs              []string
	ZKMode              bool
	PwdSaltHex          string
	IdentityPubKeyB64   string
	IdentityFingerprint string
	SecretSalt          [16]byte
	SecretDigest        [32]byte
	ConnID              string
	LastHeartbeat       time.Time
	Busy                bool
}

type SessionEntry struct {
	SessionID         string
	SessionToken      string
	ControllerReqID   string
	DeviceID          string
	ClientID          string
	HostConnID        string
	ClientConnID      string
	Authorized        bool
	CreatedAt         time.Time
	ExpiresAt         time.Time
}

type DisconnectNotice struct {
	SessionID    string
	TargetConnID string
	Reason       string
}

type SessionRegistry interface {
	RegisterDevice(ctx context.Context, req protocol.RegisterRequest, connID string) error
	ResolveDeviceID(ctx context.Context, idOrPairCode string) string
	QueryDevices(ctx context.Context, filterDeviceID string, includeList bool) []protocol.DeviceSummary
	TouchHeartbeat(ctx context.Context, connID, deviceID string) bool
	AuthenticateAndCreateSession(
		ctx context.Context,
		deviceID, password, clientID, clientConnID, sessionID, sessionToken string,
		ttl time.Duration,
	) (*SessionEntry, error)
	CreatePendingZKSession(
		ctx context.Context,
		deviceID, clientID, clientConnID, sessionID, sessionToken, controllerReqID string,
		ttl time.Duration,
	) (*SessionEntry, *DeviceEntry, error)
	CompleteZKSession(ctx context.Context, sessionID, hostConnID string, accepted bool) (*SessionEntry, *DeviceEntry, error)
	AuthorizePeer(ctx context.Context, sessionID, token, senderConnID string) (targetConnID string, err error)
	CloseSession(ctx context.Context, sessionID, senderConnID string) (*DisconnectNotice, error)
	RemoveConnection(ctx context.Context, connID, reason string) []DisconnectNotice
	SweepTimedOutDevices(ctx context.Context, timeout time.Duration) (expiredConnIDs []string, notices []DisconnectNotice)
}

type MemoryRegistry struct {
	mu           sync.RWMutex
	devices      map[string]*DeviceEntry
	byPairCode   map[string]string
	connToDevice map[string]string
	sessions     map[string]*SessionEntry
	connSessions map[string]map[string]struct{}
	nowFn        func() time.Time
}

func NewMemoryRegistry() *MemoryRegistry {
	return &MemoryRegistry{
		devices:      make(map[string]*DeviceEntry),
		byPairCode:   make(map[string]string),
		connToDevice: make(map[string]string),
		sessions:     make(map[string]*SessionEntry),
		connSessions: make(map[string]map[string]struct{}),
		nowFn:        time.Now,
	}
}

func (m *MemoryRegistry) RegisterDevice(_ context.Context, req protocol.RegisterRequest, connID string) error {
	zkMode := req.PwdSaltHex != ""
	if req.DeviceID == "" || (!zkMode && req.Secret == "") {
		return errors.New("device_id and either pwd_salt_hex (ZK mode) or secret are required")
	}

	var salt [16]byte
	var digest [32]byte
	if !zkMode {
		var err error
		salt, digest, err = auth.HashDeviceSecret(req.Secret)
		if err != nil {
			return err
		}
	}

	m.mu.Lock()
	defer m.mu.Unlock()

	if old, ok := m.devices[req.DeviceID]; ok {
		if old.PairCode != "" {
			delete(m.byPairCode, strings.ToLower(old.PairCode))
		}
		if old.ConnID != "" && old.ConnID != connID {
			delete(m.connToDevice, old.ConnID)
		}
	}

	pairCode := strings.ToLower(strings.TrimSpace(req.PairCode))
	m.devices[req.DeviceID] = &DeviceEntry{
		DeviceID:            req.DeviceID,
		PairCode:            pairCode,
		DeviceName:          req.DeviceName,
		OS:                  req.OS,
		Resolution:          req.Resolution,
		ScaleFactor:         req.ScaleFactor,
		Codecs:              append([]string(nil), req.Codecs...),
		ZKMode:              zkMode,
		PwdSaltHex:          req.PwdSaltHex,
		IdentityPubKeyB64:   req.IdentityPubKeyB64,
		IdentityFingerprint: req.IdentityFingerprint,
		SecretSalt:          salt,
		SecretDigest:        digest,
		ConnID:              connID,
		LastHeartbeat:       m.nowFn(),
		Busy:                false,
	}
	if pairCode != "" {
		m.byPairCode[pairCode] = req.DeviceID
	}
	m.connToDevice[connID] = req.DeviceID
	return nil
}

func (m *MemoryRegistry) resolveDeviceIDLocked(idOrPairCode string) string {
	trimmed := strings.TrimSpace(idOrPairCode)
	if trimmed == "" {
		return ""
	}
	if _, ok := m.devices[trimmed]; ok {
		return trimmed
	}
	if devID, ok := m.byPairCode[strings.ToLower(trimmed)]; ok {
		return devID
	}
	return trimmed
}

func (m *MemoryRegistry) ResolveDeviceID(_ context.Context, idOrPairCode string) string {
	m.mu.RLock()
	defer m.mu.RUnlock()
	return m.resolveDeviceIDLocked(idOrPairCode)
}

func (m *MemoryRegistry) QueryDevices(_ context.Context, filterDeviceID string, includeList bool) []protocol.DeviceSummary {
	m.mu.RLock()
	defer m.mu.RUnlock()

	out := make([]protocol.DeviceSummary, 0, len(m.devices))
	if filterDeviceID != "" {
		resolvedID := m.resolveDeviceIDLocked(filterDeviceID)
		if d, ok := m.devices[resolvedID]; ok {
			out = append(out, toSummary(d, true))
		}
		return out
	}
	if !includeList {
		return out
	}

	for _, d := range m.devices {
		out = append(out, toSummary(d, false))
	}
	sort.Slice(out, func(i, j int) bool { return out[i].DeviceID < out[j].DeviceID })
	return out
}

func toSummary(d *DeviceEntry, exact bool) protocol.DeviceSummary {
	authMode := "legacy"
	if d.ZKMode {
		authMode = "zk_argon2id"
	}
	s := protocol.DeviceSummary{
		DeviceID:     d.DeviceID,
		PairCode:     d.PairCode,
		DeviceName:   d.DeviceName,
		OS:           d.OS,
		Resolution:   d.Resolution,
		ScaleFactor:  d.ScaleFactor,
		Codecs:       append([]string(nil), d.Codecs...),
		Busy:         d.Busy,
		LastSeenUnix: d.LastHeartbeat.Unix(),
		AuthMode:     authMode,
	}
	if exact {
		s.PwdSaltHex = d.PwdSaltHex
		s.IdentityPubKeyB64 = d.IdentityPubKeyB64
		s.IdentityFingerprint = d.IdentityFingerprint
	}
	return s
}

func (m *MemoryRegistry) TouchHeartbeat(_ context.Context, connID, deviceID string) bool {
	m.mu.Lock()
	defer m.mu.Unlock()

	if devID, ok := m.connToDevice[connID]; ok {
		if d, exists := m.devices[devID]; exists {
			d.LastHeartbeat = m.nowFn()
			return true
		}
	}
	if deviceID != "" {
		if d, exists := m.devices[deviceID]; exists && d.ConnID == connID {
			d.LastHeartbeat = m.nowFn()
			return true
		}
	}
	return false
}

func (m *MemoryRegistry) AuthenticateAndCreateSession(
	_ context.Context,
	deviceID, password, clientID, clientConnID, sessionID, sessionToken string,
	ttl time.Duration,
) (*SessionEntry, error) {
	m.mu.Lock()
	defer m.mu.Unlock()

	dev, ok := m.devices[deviceID]
	if !ok || dev.ConnID == "" {
		return nil, ErrDeviceNotFound
	}
	if dev.ZKMode {
		return nil, ErrInvalidPassword
	}
	if dev.Busy {
		return nil, ErrDeviceBusy
	}
	if !auth.VerifyDeviceSecret(password, dev.SecretSalt[:], dev.SecretDigest[:]) {
		return nil, ErrInvalidPassword
	}

	now := m.nowFn()
	sess := &SessionEntry{
		SessionID:    sessionID,
		SessionToken: sessionToken,
		DeviceID:     deviceID,
		ClientID:     clientID,
		HostConnID:   dev.ConnID,
		ClientConnID: clientConnID,
		Authorized:   true,
		CreatedAt:    now,
		ExpiresAt:    now.Add(ttl),
	}
	dev.Busy = true
	m.sessions[sessionID] = sess
	m.addConnSessionLocked(dev.ConnID, sessionID)
	m.addConnSessionLocked(clientConnID, sessionID)

	cp := *sess
	return &cp, nil
}

func (m *MemoryRegistry) CreatePendingZKSession(
	_ context.Context,
	deviceID, clientID, clientConnID, sessionID, sessionToken, controllerReqID string,
	ttl time.Duration,
) (*SessionEntry, *DeviceEntry, error) {
	m.mu.Lock()
	defer m.mu.Unlock()

	dev, ok := m.devices[deviceID]
	if !ok || dev.ConnID == "" {
		return nil, nil, ErrDeviceNotFound
	}
	if dev.Busy {
		return nil, nil, ErrDeviceBusy
	}

	now := m.nowFn()
	// Pending sessions time out quickly (30s) until host verifies ZK proof
	pendingTTL := 30 * time.Second
	if ttl < pendingTTL {
		pendingTTL = ttl
	}
	sess := &SessionEntry{
		SessionID:       sessionID,
		SessionToken:    sessionToken,
		ControllerReqID: controllerReqID,
		DeviceID:        deviceID,
		ClientID:        clientID,
		HostConnID:      dev.ConnID,
		ClientConnID:    clientConnID,
		Authorized:      false,
		CreatedAt:       now,
		ExpiresAt:       now.Add(pendingTTL),
	}
	m.sessions[sessionID] = sess
	m.addConnSessionLocked(dev.ConnID, sessionID)
	m.addConnSessionLocked(clientConnID, sessionID)

	sessCp := *sess
	devCp := *dev
	return &sessCp, &devCp, nil
}

func (m *MemoryRegistry) CompleteZKSession(
	_ context.Context,
	sessionID, hostConnID string,
	accepted bool,
) (*SessionEntry, *DeviceEntry, error) {
	m.mu.Lock()
	defer m.mu.Unlock()

	sess, ok := m.sessions[sessionID]
	if !ok {
		return nil, nil, ErrSessionNotFound
	}
	if sess.HostConnID != hostConnID {
		return nil, nil, ErrUnauthorizedPeer
	}

	if !accepted {
		m.removeSessionLocked(sess)
		sessCp := *sess
		return &sessCp, nil, nil
	}

	dev, ok := m.devices[sess.DeviceID]
	if !ok || dev.ConnID != hostConnID {
		m.removeSessionLocked(sess)
		return nil, nil, ErrDeviceNotFound
	}
	if dev.Busy {
		m.removeSessionLocked(sess)
		return nil, nil, ErrDeviceBusy
	}

	now := m.nowFn()
	sess.Authorized = true
	sess.ExpiresAt = now.Add(time.Hour)
	dev.Busy = true

	sessCp := *sess
	devCp := *dev
	return &sessCp, &devCp, nil
}

func (m *MemoryRegistry) addConnSessionLocked(connID, sessionID string) {
	set, ok := m.connSessions[connID]
	if !ok {
		set = make(map[string]struct{})
		m.connSessions[connID] = set
	}
	set[sessionID] = struct{}{}
}

func (m *MemoryRegistry) AuthorizePeer(_ context.Context, sessionID, token, senderConnID string) (string, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()

	sess, ok := m.sessions[sessionID]
	if !ok || !sess.Authorized || m.nowFn().After(sess.ExpiresAt) {
		return "", ErrSessionNotFound
	}
	if token == "" || subtle.ConstantTimeCompare([]byte(token), []byte(sess.SessionToken)) != 1 {
		return "", ErrUnauthorizedPeer
	}
	switch senderConnID {
	case sess.HostConnID:
		return sess.ClientConnID, nil
	case sess.ClientConnID:
		return sess.HostConnID, nil
	default:
		return "", ErrUnauthorizedPeer
	}
}

func (m *MemoryRegistry) CloseSession(_ context.Context, sessionID, senderConnID string) (*DisconnectNotice, error) {
	m.mu.Lock()
	defer m.mu.Unlock()

	sess, ok := m.sessions[sessionID]
	if !ok {
		return nil, ErrSessionNotFound
	}
	var target string
	switch senderConnID {
	case sess.HostConnID:
		target = sess.ClientConnID
	case sess.ClientConnID:
		target = sess.HostConnID
	default:
		return nil, ErrUnauthorizedPeer
	}

	m.removeSessionLocked(sess)
	return &DisconnectNotice{
		SessionID:    sessionID,
		TargetConnID: target,
		Reason:       "PEER_DISCONNECT",
	}, nil
}

func (m *MemoryRegistry) RemoveConnection(_ context.Context, connID, reason string) []DisconnectNotice {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.removeConnectionLocked(connID, reason)
}

func (m *MemoryRegistry) SweepTimedOutDevices(_ context.Context, timeout time.Duration) ([]string, []DisconnectNotice) {
	m.mu.Lock()
	defer m.mu.Unlock()

	now := m.nowFn()
	var expiredConns []string
	var allNotices []DisconnectNotice

	for devID, dev := range m.devices {
		if now.Sub(dev.LastHeartbeat) > timeout {
			connID := dev.ConnID
			expiredConns = append(expiredConns, connID)
			if dev.PairCode != "" {
				delete(m.byPairCode, strings.ToLower(dev.PairCode))
			}
			delete(m.devices, devID)
			delete(m.connToDevice, connID)
			notices := m.removeConnectionLocked(connID, "HEARTBEAT_TIMEOUT")
			allNotices = append(allNotices, notices...)
		}
	}

	// Reap expired or stuck pending sessions so memory & busy flags stay bounded
	for _, sess := range m.sessions {
		if now.After(sess.ExpiresAt) {
			reason := "SESSION_EXPIRED"
			if !sess.Authorized {
				reason = "AUTH_TIMEOUT"
			}
			allNotices = append(allNotices,
				DisconnectNotice{SessionID: sess.SessionID, TargetConnID: sess.ClientConnID, Reason: reason},
				DisconnectNotice{SessionID: sess.SessionID, TargetConnID: sess.HostConnID, Reason: reason},
			)
			m.removeSessionLocked(sess)
		}
	}

	return expiredConns, allNotices
}

func (m *MemoryRegistry) removeConnectionLocked(connID, reason string) []DisconnectNotice {
	if devID, ok := m.connToDevice[connID]; ok {
		delete(m.connToDevice, connID)
		if d, exists := m.devices[devID]; exists && d.ConnID == connID {
			if d.PairCode != "" {
				delete(m.byPairCode, strings.ToLower(d.PairCode))
			}
			delete(m.devices, devID)
		}
	}

	set := m.connSessions[connID]
	if len(set) == 0 {
		delete(m.connSessions, connID)
		return nil
	}

	var notices []DisconnectNotice
	for sid := range set {
		sess, ok := m.sessions[sid]
		if !ok {
			continue
		}
		target := sess.ClientConnID
		if sess.ClientConnID == connID {
			target = sess.HostConnID
		}
		notices = append(notices, DisconnectNotice{
			SessionID:    sid,
			TargetConnID: target,
			Reason:       reason,
		})
		m.removeSessionLocked(sess)
	}
	delete(m.connSessions, connID)
	return notices
}

func (m *MemoryRegistry) removeSessionLocked(sess *SessionEntry) {
	delete(m.sessions, sess.SessionID)
	if s := m.connSessions[sess.HostConnID]; s != nil {
		delete(s, sess.SessionID)
		if len(s) == 0 {
			delete(m.connSessions, sess.HostConnID)
		}
	}
	if s := m.connSessions[sess.ClientConnID]; s != nil {
		delete(s, sess.SessionID)
		if len(s) == 0 {
			delete(m.connSessions, sess.ClientConnID)
		}
	}
	if dev, ok := m.devices[sess.DeviceID]; ok {
		dev.Busy = len(m.connSessions[dev.ConnID]) > 0
	}
}
