import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

export const IS_WEB = import.meta.env.MODE === 'web'

export class UnauthorizedError extends Error {}

/** fetch kèm cookie phiên; 401 (trừ đăng nhập) báo `bf-unauthorized` rồi ném UnauthorizedError. */
async function webRaw(path: string, init: RequestInit = {}): Promise<Response> {
  const r = await fetch(path, { credentials: 'same-origin', ...init })
  if (r.status === 401 && path !== '/ui/login') {
    window.dispatchEvent(new Event('bf-unauthorized'))
    throw new UnauthorizedError('Chưa đăng nhập')
  }
  return r
}

async function webFetch<T>(path: string, init: RequestInit = {}): Promise<T> {
  const r = await webRaw(path, init)
  const body = r.headers.get('content-type')?.includes('application/json')
    ? await r.json().catch(() => null)
    : null
  if (!r.ok) throw new Error(body?.error ?? `Lỗi ${r.status}`)
  return body as T
}

const webPost = <T>(path: string, data: unknown): Promise<T> =>
  webFetch<T>(path, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(data)
  })

export { webFetch, webPost, webRaw }

export const call = <T>(method: string, ...args: unknown[]): Promise<T> =>
  IS_WEB
    ? webPost<{ result: T }>('/ui/call', { method, args }).then((r) => r.result)
    : invoke<T>('bf_call', { method, args })

let source: EventSource | null = null
let everOpened = false
const listeners = new Map<string, Set<(data: unknown) => void>>()

function emit(name: string, data: unknown): void {
  listeners.get(name)?.forEach((cb) => cb(data))
}

function closeSource(): void {
  source?.close()
  source = null
  everOpened = false
}

function ensureSource(): void {
  if (source && source.readyState !== EventSource.CLOSED) return
  closeSource()
  const es = new EventSource('/ui/events')
  source = es
  es.addEventListener('open', () => {
    // Kết nối lại sau khi rớt: làm mới một lần vì có thể đã lỡ sự kiện.
    if (everOpened) emit('change', null)
    everOpened = true
  })
  for (const name of ['change', 'engine-progress']) {
    es.addEventListener(name, (e) => {
      let data: unknown = null
      try {
        data = JSON.parse((e as MessageEvent).data || 'null')
      } catch {
        // bỏ qua tin hỏng
      }
      emit(name, data)
    })
  }
}

if (IS_WEB) window.addEventListener('bf-unauthorized', closeSource)

/** Đăng ký sự kiện; trả hàm huỷ đồng bộ. Desktop: sự kiện Tauri "bf-<name>". Web: SSE. */
export function on<T>(name: 'change' | 'engine-progress', cb: (payload: T) => void): () => void {
  if (IS_WEB) {
    ensureSource()
    const set = listeners.get(name) ?? new Set()
    set.add(cb as (d: unknown) => void)
    listeners.set(name, set)
    return () => {
      set.delete(cb as (d: unknown) => void)
      if ([...listeners.values()].every((x) => x.size === 0)) closeSource()
    }
  }
  let un: (() => void) | null = null
  let cancelled = false
  void listen<T>(`bf-${name}`, (e) => cb(e.payload))
    .then((f) => {
      if (cancelled) f()
      else un = f
    })
    .catch(() => {})
  return () => {
    cancelled = true
    un?.()
  }
}

/** Chọn một file .crx/.zip trong trình duyệt. */
export function pickFile(accept: string): Promise<File | null> {
  return new Promise((resolve) => {
    const input = document.createElement('input')
    input.type = 'file'
    input.accept = accept
    input.style.display = 'none'
    document.body.appendChild(input)
    let done = false
    const finish = (f: File | null): void => {
      if (done) return
      done = true
      window.removeEventListener('focus', onFocus)
      input.remove()
      resolve(f)
    }
    // Trình duyệt không có sự kiện cancel: khi cửa sổ lấy lại focus mà chưa có file thì coi là huỷ.
    const onFocus = (): void => {
      setTimeout(() => finish(input.files?.[0] ?? null), 1000)
    }
    input.onchange = () => finish(input.files?.[0] ?? null)
    input.oncancel = () => finish(null)
    window.addEventListener('focus', onFocus)
    input.click()
  })
}
