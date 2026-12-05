import type { CoreInfo } from '../types'
import { IconFolderOpen } from '@tabler/icons-react'
import { useEffect, useState } from 'react'
import { api, type ApiStatus } from '../api'
import { CapMonsterCard } from '../CapMonsterCard'
import { IS_WEB } from '../transport'
import { Banner } from '../ui'

interface Props {
  info: CoreInfo
  apiInfo: ApiStatus | null
}

const PLATFORM: Record<CoreInfo['hostPlatform'], string> = {
  macos: 'macOS',
  windows: 'Windows',
  linux: 'Linux'
}

interface WebApiInfo {
  port: number
  publicUrl: string | null
  tokenPath: string
}

function WebApiHelp(): React.JSX.Element | null {
  const [web, setWeb] = useState<WebApiInfo | null>(null)
  useEffect(() => {
    api
      .apiInfo()
      .then(setWeb)
      .catch(() => setWeb(null))
  }, [])
  if (!web) return null
  const base = web.publicUrl ?? `http://127.0.0.1:${web.port}`
  const wsBase = base.replace(/^http/, 'ws')
  return (
    <>
      <dl className="kv" style={{ marginBottom: 14 }}>
        <dt>File token</dt>
        <dd className="mono">{web.tokenPath}</dd>
        <dt>Xem token</dt>
        <dd className="mono">sudo -u bf bf server token --show</dd>
        {web.publicUrl && (
          <>
            <dt>URL công khai</dt>
            <dd className="mono">{web.publicUrl}</dd>
          </>
        )}
      </dl>
      <p className="faint" style={{ marginBottom: 8 }}>
        Điều khiển hồ sơ từ xa bằng Playwright (thay remoteCdpUrl bằng trường remoteCdpUrl mà API
        trả về khi khởi động hồ sơ, dạng {wsBase}/v1/profiles/&lt;id&gt;/cdp):
      </p>
      <pre className="mono" style={{ whiteSpace: 'pre-wrap', margin: 0 }}>
        {`const browser = await chromium.connectOverCDP(remoteCdpUrl, {\n  headers: { Authorization: 'Bearer <token>' }\n})`}
      </pre>
      <p className="faint" style={{ marginTop: 12 }}>
        File token tương đương mật khẩu: ai đọc được nó là điều khiển được mọi hồ sơ và lấy được
        cookie.
      </p>
    </>
  )
}

export function SettingsPage({ info, apiInfo }: Props): React.JSX.Element {
  return (
    <div className="page">
      <div className="page-head">
        <h1>Cài đặt</h1>
      </div>

      <div className="card card-pad">
        <div className="card-head">
          <h2>Nhân trình duyệt</h2>
          <span className="pill ok">
            <span className="dot ok" />
            Đã cài
          </span>
        </div>
        <dl className="kv">
          <dt>Phiên bản</dt>
          <dd className="mono">fingerprint-chromium {info.engineVersion}</dd>
          <dt>Máy này</dt>
          <dd>{PLATFORM[info.hostPlatform]}</dd>
        </dl>
      </div>

      <div className="card card-pad">
        <div className="card-head">
          <h2>API cục bộ, lệnh bf và MCP</h2>
          {apiInfo?.running ? (
            <span className="pill ok">
              <span className="dot ok" />
              Đang chạy
            </span>
          ) : apiInfo?.enabled ? (
            <span className="pill fail">
              <span className="dot fail" />
              Không chạy
            </span>
          ) : (
            <span className="pill">
              <span className="dot idle" />
              Đã tắt
            </span>
          )}
        </div>
        {apiInfo?.enabled && !apiInfo.running && (
          <Banner kind="error">{apiInfo.error ?? 'Không rõ lý do'}</Banner>
        )}
        {apiInfo && !apiInfo.enabled && (
          <Banner kind="info">API bị tắt vì app được mở với biến môi trường BF_API=0.</Banner>
        )}
        {IS_WEB && apiInfo?.running && <WebApiHelp />}
        {!IS_WEB && apiInfo?.running && (
          <>
            <dl className="kv" style={{ marginBottom: 14 }}>
              <dt>Địa chỉ</dt>
              <dd className="mono">http://127.0.0.1:{apiInfo.port}</dd>
              <dt>Xác thực</dt>
              <dd>Mọi request cần header Authorization: Bearer &lt;token&gt;</dd>
            </dl>
            <button className="btn" onClick={() => void api.revealApiToken()}>
              <IconFolderOpen size={15} />
              Hiện file token
            </button>
            <p className="faint" style={{ marginTop: 12 }}>
              File token tương đương mật khẩu: ai đọc được nó là điều khiển được mọi hồ sơ và lấy
              được cookie. Xoá file rồi mở lại app để đổi token. Cách dùng lệnh bf và MCP xem trong
              hướng dẫn sử dụng.
            </p>
          </>
        )}
      </div>

      <CapMonsterCard />
    </div>
  )
}
