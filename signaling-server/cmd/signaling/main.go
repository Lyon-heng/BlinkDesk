package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"os"
	"os/signal"
	"syscall"
	"time"

	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/auth"
	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/config"
	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/registry"
	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/tailnet"
	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/ws"
)

func main() {
	logger := slog.New(slog.NewJSONHandler(os.Stdout, &slog.HandlerOptions{Level: slog.LevelInfo}))

	cfg, err := config.LoadFromEnv()
	if err != nil {
		logger.Error("failed to load configuration", "err", err)
		os.Exit(1)
	}

	authSvc, err := auth.NewService(
		cfg.StunURLs,
		cfg.TurnURLs,
		cfg.TurnUsername,
		cfg.TurnPassword,
		cfg.TurnStaticSecret,
		cfg.TurnCredTTL,
		cfg.MaxAuthPerMin,
		cfg.MaxQueryPerMin,
	)
	if err != nil {
		logger.Error("failed to initialize auth service", "err", err)
		os.Exit(1)
	}

	reg := registry.NewMemoryRegistry()
	srv := ws.NewServer(cfg, authSvc, reg, logger)

	sweeperCtx, sweeperCancel := context.WithCancel(context.Background())
	defer sweeperCancel()
	go srv.RunHeartbeatSweeper(sweeperCtx)

	wsPort := tailnet.ParseListenPort(cfg.ListenAddr, 8443)
	var tsMgr *tailnet.Manager
	if cfg.TailscaleEnable {
		tsMgr, err = tailnet.Start(tailnet.Options{
			StateDir:         cfg.TailscaleStateDir,
			Hostname:         cfg.TailscaleHostname,
			WsPort:           wsPort,
			TurnPort:         cfg.TailscaleTurnPort,
			TurnStaticSecret: cfg.TurnStaticSecret,
			TurnUsername:     cfg.TurnUsername,
			TurnPassword:     cfg.TurnPassword,
			Logger:           logger,
		})
		if err != nil {
			logger.Error("failed to initialize embedded tailscale node", "err", err)
		}
	}

	rootMux := http.NewServeMux()
	if tsMgr != nil {
		rootMux.HandleFunc("/tailscale/status", tsMgr.HandleStatus)
		rootMux.HandleFunc("/tailscale/login", tsMgr.HandleLogin)
		rootMux.HandleFunc("/tailscale/logout", tsMgr.HandleLogout)
	} else {
		disabledHandler := func(w http.ResponseWriter, _ *http.Request) {
			w.Header().Set("Content-Type", "application/json")
			_ = json.NewEncoder(w).Encode(tailnet.StatusSnapshot{
				Enabled: false,
				State:   "Disabled",
			})
		}
		rootMux.HandleFunc("/tailscale/status", disabledHandler)
		rootMux.HandleFunc("/tailscale/login", disabledHandler)
		rootMux.HandleFunc("/tailscale/logout", disabledHandler)
	}
	rootMux.Handle("/", srv.Handler())

	httpSrv := &http.Server{
		Addr:              cfg.ListenAddr,
		Handler:           rootMux,
		ReadHeaderTimeout: 10 * time.Second,
	}

	var tsHTTPSrv *http.Server
	if tsMgr != nil {
		tsLn, lnErr := tsMgr.ListenTCP(fmt.Sprintf(":%d", wsPort))
		if lnErr != nil {
			logger.Error("failed to listen on tailscale tcp port", "port", wsPort, "err", lnErr)
		} else {
			tsHTTPSrv = &http.Server{
				Handler:           srv.Handler(),
				ReadHeaderTimeout: 10 * time.Second,
			}
			go func() {
				logger.Info("tailscale signaling listener ready", "port", wsPort)
				if serveErr := tsHTTPSrv.Serve(tsLn); serveErr != nil && !errors.Is(serveErr, http.ErrServerClosed) {
					logger.Warn("tailscale http server stopped", "err", serveErr)
				}
			}()
		}
	}

	go func() {
		logger.Info(
			"signaling server listening",
			"addr", cfg.ListenAddr,
			"tls", cfg.TLSCertFile != "",
			"turn_ephemeral_rest", cfg.TurnStaticSecret != "",
			"allow_public_list", cfg.AllowPublicList,
			"tailscale_enable", cfg.TailscaleEnable,
			"heartbeat_timeout", cfg.HeartbeatTimeout.String(),
		)
		var serveErr error
		if cfg.TLSCertFile != "" {
			serveErr = httpSrv.ListenAndServeTLS(cfg.TLSCertFile, cfg.TLSKeyFile)
		} else {
			serveErr = httpSrv.ListenAndServe()
		}
		if serveErr != nil && !errors.Is(serveErr, http.ErrServerClosed) {
			logger.Error("http server error", "err", serveErr)
			os.Exit(1)
		}
	}()

	sigCh := make(chan os.Signal, 1)
	signal.Notify(sigCh, syscall.SIGINT, syscall.SIGTERM)
	<-sigCh

	logger.Info("shutting down signaling server")
	sweeperCancel()
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	_ = httpSrv.Shutdown(ctx)
	if tsHTTPSrv != nil {
		_ = tsHTTPSrv.Shutdown(ctx)
	}
	if tsMgr != nil {
		_ = tsMgr.Close()
	}
}
