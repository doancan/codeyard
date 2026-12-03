package main

import (
	"encoding/xml"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
)

func loginEntryPath() (string, error) {
	if runtime.GOOS == "darwin" {
		home, err := os.UserHomeDir()
		return filepath.Join(home, "Library", "LaunchAgents", "dev.codeyard.runtime.plist"), err
	}
	config, err := os.UserConfigDir()
	return filepath.Join(config, "autostart", "dev.codeyard.runtime.desktop"), err
}

func loginEntry(exe, root string) (string, error) {
	for _, value := range []string{exe, root} {
		if strings.ContainsAny(value, "\n\r\t") {
			return "", fmt.Errorf("unsupported control character in login entry path")
		}
	}
	if runtime.GOOS == "darwin" {
		escape := func(value string) string {
			var out strings.Builder
			xml.EscapeText(&out, []byte(value))
			return out.String()
		}
		return fmt.Sprintf(`<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>dev.codeyard.runtime</string>
<key>ProgramArguments</key><array><string>%s</string><string>serve</string></array>
<key>EnvironmentVariables</key><dict><key>CODEYARD_RUNTIME_STORE</key><string>%s</string></dict>
<key>RunAtLoad</key><true/>
</dict></plist>
`, escape(exe), escape(root)), nil
	}
	// Exec arguments undergo desktop-entry unescaping before command-line tokenization.
	quote := func(s string) string {
		replacer := strings.NewReplacer(`\`, `\\\\`, `"`, `\\"`, "$", `\\$`, "`", "\\\\`", "%", "%%")
		return `"` + replacer.Replace(s) + `"`
	}
	return fmt.Sprintf("[Desktop Entry]\nType=Application\nName=Codeyard Runtime\nExec=/usr/bin/env %s %s serve\nTerminal=false\n",
		quote("CODEYARD_RUNTIME_STORE="+root), quote(exe)), nil
}

func startAtLoginCLI(root string, args []string) error {
	path, err := loginEntryPath()
	if err != nil {
		return err
	}
	if len(args) == 0 {
		_, err := os.Stat(path)
		if os.IsNotExist(err) {
			fmt.Println("disabled")
			return nil
		}
		if err == nil {
			fmt.Println("enabled")
		}
		return err
	}
	if len(args) == 1 && args[0] == "disable" {
		if err := os.Remove(path); !os.IsNotExist(err) {
			return err
		}
		return nil
	}
	if len(args) != 1 || args[0] != "enable" {
		return fmt.Errorf("usage: start-at-login [enable|disable]")
	}
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	entry, err := loginEntry(exe, root)
	if err != nil {
		return err
	}
	if err = os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		return err
	}
	file, err := os.CreateTemp(filepath.Dir(path), ".codeyard-login-*")
	if err != nil {
		return err
	}
	defer os.Remove(file.Name())
	_, writeErr := file.WriteString(entry)
	closeErr := file.Close()
	if writeErr != nil {
		return writeErr
	}
	if closeErr != nil {
		return closeErr
	}
	return os.Rename(file.Name(), path)
}
