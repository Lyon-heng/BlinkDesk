package protocol

import (
	"encoding/json"
	"time"
)

// Fixed signaling message types required by the protocol specification.
const (
	TypeRegister     = "register"
	TypeQuery        = "query"
	TypeAuth         = "auth"
	TypeOffer        = "offer"
	TypeAnswer       = "answer"
	TypeIceCandidate = "ice_candidate"
	TypeHeartbeat    = "heartbeat"
	TypeDisconnect   = "disconnect"
)

// Message is the uniform JSON envelope for all WebSocket signaling frames.
type Message struct {
	Type      string          `json:"type"`
	RequestID string          `json:"request_id,omitempty"`
	SessionID string          `json:"session_id,omitempty"`
	TsMs      int64           `json:"ts_ms"`
	Payload   json.RawMessage `json:"payload"`
}

func NewMessage(msgType, requestID, sessionID string, payload any) (Message, error) {
	raw, err := json.Marshal(payload)
	if err != nil {
		return Message{}, err
	}
	return Message{
		Type:      msgType,
		RequestID: requestID,
		SessionID: sessionID,
		TsMs:      time.Now().UnixMilli(),
		Payload:   raw,
	}, nil
}

// ============================================================================
// 1. register (PC 被控端上线注册)
// Zero-Knowledge 模式仅上传 pwd_salt_hex + 公钥身份指纹，服务端不持有口令或口令等价物。
// ============================================================================

type RegisterRequest struct {
	DeviceID            string   `json:"device_id"`
	PairCode            string   `json:"pair_code,omitempty"`
	Secret              string   `json:"secret,omitempty"` // Legacy fallback only when pwd_salt_hex is absent
	PwdSaltHex          string   `json:"pwd_salt_hex,omitempty"`
	IdentityPubKeyB64   string   `json:"ed25519_pub_key_b64,omitempty"`
	IdentityFingerprint string   `json:"identity_fingerprint,omitempty"`
	DeviceName          string   `json:"device_name"`
	OS                  string   `json:"os"`
	LanIPs              []string `json:"lan_ips,omitempty"` // Accepted for host audit logs; NEVER exposed on query
	Resolution          string   `json:"resolution,omitempty"`
	ScaleFactor         float32  `json:"scale_factor,omitempty"`
	Codecs              []string `json:"codecs,omitempty"`
}

type RegisterResponse struct {
	OK                   bool   `json:"ok"`
	DeviceID             string `json:"device_id,omitempty"`
	PairCode             string `json:"pair_code,omitempty"`
	HeartbeatIntervalSec int    `json:"heartbeat_interval_sec,omitempty"`
	HeartbeatTimeoutSec  int    `json:"heartbeat_timeout_sec,omitempty"`
	Error                string `json:"error,omitempty"`
}

// ============================================================================
// 2. query (按设备 ID 单查以获取零知识盐值/Nonce/身份指纹；公网默认禁止无鉴权全量枚举且永不返回内网 IP)
// ============================================================================

type QueryRequest struct {
	DeviceID string `json:"device_id,omitempty"`
}

type DeviceSummary struct {
	DeviceID            string   `json:"device_id"`
	PairCode            string   `json:"pair_code,omitempty"`
	DeviceName          string   `json:"device_name"`
	OS                  string   `json:"os"`
	Resolution          string   `json:"resolution,omitempty"`
	ScaleFactor         float32  `json:"scale_factor,omitempty"`
	Codecs              []string `json:"codecs,omitempty"`
	Busy                bool     `json:"busy"`
	LastSeenUnix        int64    `json:"last_seen_unix"`
	AuthMode            string   `json:"auth_mode,omitempty"` // "zk_argon2id" or "legacy"
	PwdSaltHex          string   `json:"pwd_salt_hex,omitempty"`
	ChallengeNonce      string   `json:"challenge_nonce,omitempty"`
	IdentityPubKeyB64   string   `json:"ed25519_pub_key_b64,omitempty"`
	IdentityFingerprint string   `json:"identity_fingerprint,omitempty"`
}

type QueryResponse struct {
	Devices []DeviceSummary `json:"devices"`
}

// ============================================================================
// 3. auth (Zero-Knowledge 双向 Argon2id + HMAC-SHA256 挑战应答 & Host 验证回传)
// ============================================================================

type AuthRequest struct {
	// Controller -> Server
	DeviceID       string `json:"device_id"`
	Password       string `json:"password,omitempty"` // Legacy fallback only if host has no pwd_salt_hex
	NonceHex       string `json:"nonce_hex,omitempty"`
	ClientProofHex string `json:"client_proof_hex,omitempty"`
	SessionReqID   string `json:"session_req_id,omitempty"`
	ClientID       string `json:"client_id"`
	ClientName     string `json:"client_name,omitempty"`

	// Host -> Server (after host verifies client_proof_hex locally)
	HostConfirm  *bool  `json:"ok,omitempty"`
	SessionID    string `json:"session_id,omitempty"`
	HostProofHex string `json:"host_proof_hex,omitempty"`
	Error        string `json:"error,omitempty"`
}

type IceServer struct {
	URLs       []string `json:"urls"`
	Username   string   `json:"username,omitempty"`
	Credential string   `json:"credential,omitempty"`
}

type AuthResponse struct {
	OK                  bool        `json:"ok"`
	SessionID           string      `json:"session_id,omitempty"`
	SessionToken        string      `json:"session_token,omitempty"`
	DeviceID            string      `json:"device_id,omitempty"`
	HostProofHex        string      `json:"host_proof_hex,omitempty"`
	NonceHex            string      `json:"nonce_hex,omitempty"`
	IdentityPubKeyB64   string      `json:"ed25519_pub_key_b64,omitempty"`
	IdentityFingerprint string      `json:"identity_fingerprint,omitempty"`
	IceServers          []IceServer `json:"ice_servers,omitempty"`
	Error               string      `json:"error,omitempty"`
}

type PeerReadyNotice struct {
	OK             bool        `json:"ok"`
	SessionID      string      `json:"session_id"`
	SessionToken   string      `json:"session_token"`
	ClientID       string      `json:"client_id"`
	ClientName     string      `json:"client_name,omitempty"`
	AuthVerifying  bool        `json:"auth_verifying,omitempty"`
	NonceHex       string      `json:"nonce_hex,omitempty"`
	ClientProofHex string      `json:"client_proof_hex,omitempty"`
	SessionReqID   string      `json:"session_req_id,omitempty"`
	IceServers     []IceServer `json:"ice_servers"`
}

// ============================================================================
// 4. offer / 5. answer / 6. ice_candidate (仅在 Host 与信令双向鉴权完成后转发)
// ============================================================================

type SDPPayload struct {
	SessionToken string `json:"session_token"`
	SDP          string `json:"sdp"`
}

type IceCandidatePayload struct {
	SessionToken  string `json:"session_token"`
	Candidate     string `json:"candidate"`
	SdpMid        string `json:"sdp_mid"`
	SdpMLineIndex uint16 `json:"sdp_m_line_index"`
}

// ============================================================================
// 7. heartbeat (双向保活)
// ============================================================================

type HeartbeatPayload struct {
	DeviceID string `json:"device_id,omitempty"`
	Seq      uint64 `json:"seq"`
}

type HeartbeatAckPayload struct {
	OK           bool   `json:"ok"`
	Seq          uint64 `json:"seq"`
	ServerTimeMs int64  `json:"server_time_ms"`
}

// ============================================================================
// 8. disconnect (主动断开会话或超时下线通知)
// ============================================================================

type DisconnectPayload struct {
	Reason string `json:"reason"`
	Error  string `json:"error,omitempty"`
}
