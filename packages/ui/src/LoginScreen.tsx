import { IconFingerprint } from '@tabler/icons-react'
import { useEffect, useState } from 'react'
import { api, cleanError } from './api'
import { Banner } from './ui'

export function LoginScreen({ onDone }: { onDone: () => void }): React.JSX.Element {
  const [passwordSet, setPasswordSet] = useState<boolean | null>(null)
  const [password, setPassword] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  useEffect(() => {
    api
      .webSession()
      .then((s) => {
        setPasswordSet(s.passwordSet)
        if (s.loggedIn) onDone()
      })
      .catch((e) => setError(cleanError(e)))
  }, [onDone])

  const submit = async (e: React.FormEvent): Promise<void> => {
    e.preventDefault()
    if (busy) return
    setBusy(true)
    setError('')
    try {
      await api.login(password)
      setPassword('')
      onDone()
    } catch (err) {
      setError(cleanError(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="gate">
      <div className="card">
        <div className="brand-mark">
          <IconFingerprint size={24} />
        </div>
        <h1>Browser Fingerprint</h1>
        {error && <Banner kind="error">{error}</Banner>}
        {passwordSet === false ? (
          <p>
            Chưa đặt mật khẩu. Trên VPS chạy:{' '}
            <span className="mono">sudo -u bf bf server set-password</span>
          </p>
        ) : passwordSet === true ? (
          <form onSubmit={(e) => void submit(e)}>
            <div className="field">
              <label htmlFor="bf-password">Mật khẩu</label>
              <input
                id="bf-password"
                type="password"
                autoFocus
                autoComplete="current-password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
              />
            </div>
            <button className="btn primary" type="submit" disabled={busy || password === ''}>
              {busy ? 'Đang đăng nhập…' : 'Đăng nhập'}
            </button>
          </form>
        ) : (
          !error && <p>Đang tải…</p>
        )}
      </div>
    </div>
  )
}
