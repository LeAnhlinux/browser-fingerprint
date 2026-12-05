import { invoke } from '@tauri-apps/api/core'
import { IS_WEB, call, on, pickFile, webFetch, webPost, webRaw } from './transport'
import type {
  BulkCreateInput,
  CoreInfo,
  LocaleApplyResult,
  ProxyImportResult,
  ProxyProtocol,
  Group,
  NewProxy,
  Profile,
  ProfileFilter,
  ProfileInput,
  ProfileUpdate,
  CookieImportResult,
  Extension,
  ProfileView,
  ProxyPatch,
  ProxyView,
  RunInfo,
  FingerprintSnapshot,
  CapMonsterStatus
} from './types'

export const bridge = {
  onChange: (cb: () => void) => on<null>('change', () => cb()),
  onEngineProgress: (cb: (received: number, total: number) => void) =>
    on<[number, number]>('engine-progress', ([r, t]) => cb(r, t))
}

export interface ApiStatus {
  enabled: boolean
  running: boolean
  port: number
  error: string | null
}

export const api = {
  info: () => call<CoreInfo>('info'),
  installEngine: () =>
    IS_WEB ? webPost<void>('/ui/engine/install', {}) : invoke<void>('install_engine'),
  listProfiles: (filter: ProfileFilter = {}) => call<ProfileView[]>('listProfiles', filter),
  createProfile: (input: ProfileInput) => call<Profile>('createProfile', input),
  updateProfile: (id: string, patch: ProfileUpdate) => call<Profile>('updateProfile', id, patch),
  importCookies: (id: string, text: string) => call<CookieImportResult>('importCookies', id, text),
  exportCookies: async (id: string) => {
    if (!IS_WEB) return invoke<{ saved: boolean; count: number }>('export_cookies', { profileId: id })
    const r = await webRaw(`/ui/profiles/${encodeURIComponent(id)}/cookies.json`)
    if (!r.ok) throw new Error((await r.json().catch(() => null))?.error ?? `Lỗi ${r.status}`)
    const disp = r.headers.get('content-disposition') ?? ''
    const star = /filename\*=UTF-8''([^;]+)/i.exec(disp)?.[1]
    let name = /filename="([^"]+)"/.exec(disp)?.[1] ?? 'cookies.json'
    if (star) {
      try {
        name = decodeURIComponent(star)
      } catch {
        // giữ tên ASCII
      }
    }
    const url = URL.createObjectURL(await r.blob())
    const a = document.createElement('a')
    a.href = url
    a.download = name
    a.click()
    setTimeout(() => URL.revokeObjectURL(url), 1000)
    return { saved: true, count: Number(r.headers.get('x-cookie-count') ?? 0) }
  },
  listExtensions: () => call<Extension[]>('listExtensions'),
  addExtension: async (kind: 'folder' | 'file') => {
    if (!IS_WEB) return invoke<Extension | null>('add_extension', { kind })
    const f = await pickFile('.crx,.zip')
    if (!f) return null
    return webFetch<Extension>('/ui/extensions', {
      method: 'POST',
      headers: { 'x-file-name': encodeURIComponent(f.name) },
      body: f
    })
  },
  deleteExtension: (id: string) => call<void>('deleteExtension', id),
  updateExtension: async (id: string, kind: 'folder' | 'file') => {
    if (!IS_WEB) {
      return invoke<{ before: Extension; after: Extension } | null>('update_extension', { id, kind })
    }
    const f = await pickFile('.crx,.zip')
    if (!f) return null
    return webFetch<{ before: Extension; after: Extension }>(
      `/ui/extensions/${encodeURIComponent(id)}`,
      { method: 'PUT', headers: { 'x-file-name': encodeURIComponent(f.name) }, body: f }
    )
  },
  setProfileExtensions: (id: string, extensionIds: string[]) =>
    call<void>('setProfileExtensions', id, extensionIds),
  setGroupExtensions: (groupId: string, extensionIds: string[]) =>
    call<void>('setGroupExtensions', groupId, extensionIds),
  listGroupExtensions: () => call<Record<string, string[]>>('listGroupExtensions'),
  deleteProfile: (id: string) => call<void>('deleteProfile', id),
  measureFingerprint: (id: string) => call<FingerprintSnapshot>('measureFingerprint', id),
  regenerateFingerprint: (id: string) => call<Profile>('regenerateFingerprint', id),
  listGroups: () => call<Group[]>('listGroups'),
  createGroup: (name: string) => call<Group>('createGroup', name),
  renameGroup: (id: string, name: string) => call<void>('renameGroup', id, name),
  deleteGroup: (id: string) => call<void>('deleteGroup', id),
  listProxies: () => call<ProxyView[]>('listProxies'),
  createProxy: (input: NewProxy) => call<ProxyView>('createProxy', input),
  updateProxy: (id: string, patch: ProxyPatch) => call<ProxyView>('updateProxy', id, patch),
  deleteProxy: (id: string) => call<void>('deleteProxy', id),
  importProxies: (text: string, defaultProtocol: ProxyProtocol) =>
    call<ProxyImportResult>('importProxies', text, defaultProtocol),
  checkProxy: (id: string) => call<ProxyView>('checkProxy', id),
  checkProxies: (ids: string[]) => call<void>('checkProxies', ids),
  createProfilesBulk: (input: BulkCreateInput) => call<Profile[]>('createProfilesBulk', input),
  updateProfilesBulk: (
    ids: string[],
    patch: { groupId?: string | null; proxyId?: string | null }
  ) => call<number>('updateProfilesBulk', ids, patch),
  assignUnusedProxies: (ids: string[]) => call<number>('assignUnusedProxies', ids),
  applyProxyLocale: (ids: string[]) => call<LocaleApplyResult>('applyProxyLocale', ids),
  apiStatus: () =>
    IS_WEB
      ? webFetch<{ port: number }>('/ui/api-info').then(
          (i): ApiStatus => ({ enabled: true, running: true, port: i.port, error: null })
        )
      : invoke<ApiStatus>('api_status'),
  revealApiToken: () => (IS_WEB ? Promise.resolve(false) : invoke<boolean>('reveal_api_token')),
  webSession: () =>
    IS_WEB
      ? webFetch<{ loggedIn: boolean; passwordSet: boolean }>('/ui/session')
      : Promise.reject(new Error('Chỉ có ở bản web')),
  login: (password: string) =>
    IS_WEB ? webPost<void>('/ui/login', { password }) : Promise.reject(new Error('Chỉ có ở bản web')),
  logout: () => (IS_WEB ? webPost<void>('/ui/logout', {}) : Promise.reject(new Error('Chỉ có ở bản web'))),
  apiInfo: () =>
    IS_WEB
      ? webFetch<{ port: number; publicUrl: string | null; tokenPath: string }>('/ui/api-info')
      : Promise.reject(new Error('Chỉ có ở bản web')),
  capmonsterStatus: () => call<CapMonsterStatus>('capmonsterStatus'),
  setCapMonsterKey: (key: string | null) => call<void>('setCapMonsterKey', key),
  capmonsterBalance: () => call<number>('capmonsterBalance'),
  installCapMonsterExtension: () => call<Extension>('installCapMonsterExtension'),
  launch: (id: string) => call<RunInfo>('launch', id),
  stop: (id: string) => call<void>('stop', id)
}

export function cleanError(e: unknown): string {
  const msg = typeof e === 'string' ? e : e instanceof Error ? e.message : String(e)
  return msg.replace(/^\w*Error: /, '')
}
