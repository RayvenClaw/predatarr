import { useQuery } from "@tanstack/react-query";
import { api, baseUrl, unwrap } from "../../api/client";
import { Alert, Button, buttonClass, Card, cx, ui } from "../../components/ui";
import { install, platform, useInstall, type Platform } from "../../lib/install";
import s from "./Settings.module.css";

const INSTALL_STEPS: Record<Platform, string> = {
  android: "Open your browser's menu and choose Install app or Add to Home screen.",
  ios: "In Safari, tap Share, then Add to Home Screen.",
  other: "Look for the install icon in your browser's address bar, or for Install in its menu.",
};

const TRUST_STEPS: Record<Platform, string[]> = {
  android: [
    "Open Android's Settings, search for CA certificate and choose it.",
    "Choose Install anyway, then pick the downloaded file.",
  ],
  ios: [
    "Allow the download in Safari.",
    "In Settings, open General, then VPN & Device Management, and install the profile.",
    "Open General, then About, then Certificate Trust Settings, and turn on predatarr local CA.",
  ],
  other: ["Add the downloaded file to your system's or browser's certificate authorities."],
};

/** How to make this device trust the server, which it needs before any browser will install. */
function TrustSteps({ sha256 }: { sha256: string }) {
  return (
    <>
      <ol className={s.steps}>
        <li>
          <a
            className={buttonClass("secondary", "sm")}
            href={`${baseUrl()}/api/v1/system/certificate/download`}
            download
          >
            Download certificate
          </a>
        </li>
        {TRUST_STEPS[platform()].map((step) => (
          <li key={step}>{step}</li>
        ))}
        <li>Come back here and reload the page.</li>
      </ol>
      <p className={ui.hint}>
        The certificate is good only for this server's addresses. Its SHA-256 fingerprint, also in
        the server's log at every start: <code className={s.fingerprint}>{sha256}</code>
      </p>
    </>
  );
}

function Untrusted() {
  const certificate = useQuery({
    queryKey: ["system", "certificate"],
    queryFn: () => unwrap(api.GET("/api/v1/system/certificate")),
  });
  return (
    <>
      <Alert>
        This device does not trust the server's certificate yet, so your browser will not install
        predatarr.
      </Alert>
      {certificate.data?.sha256 ? <TrustSteps sha256={certificate.data.sha256} /> : null}
    </>
  );
}

export function InstallCard() {
  const { installed, offered, untrusted } = useInstall();
  return (
    <Card aria-labelledby="install-title">
      <h2 id="install-title" className={ui.cardTitle}>
        Install as an app
      </h2>
      {installed ? (
        <p className={ui.hint}>predatarr is installed on this device.</p>
      ) : untrusted ? (
        <Untrusted />
      ) : offered ? (
        <>
          <p className={ui.hint}>Opens predatarr from your home screen in its own window.</p>
          <div className={cx(ui.actions, s.install)}>
            <Button variant="primary" onClick={() => void install()}>
              Install predatarr
            </Button>
          </div>
        </>
      ) : (
        <p className={ui.hint}>{INSTALL_STEPS[platform()]}</p>
      )}
    </Card>
  );
}
