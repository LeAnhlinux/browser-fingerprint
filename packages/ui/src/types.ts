// Chỉ gồm kiểu, chép từ packages/core/src/{types,core,store,launcher}.ts. Không có mã chạy.

export type Platform = 'macos' | 'windows' | 'linux'
export type ProxyProtocol = 'http' | 'socks5'

export interface Profile {
  id: string
  name: string
  groupId: string | null
  notes: string
  seed: number
  platform: Platform
  platformVersion: string | null
  brand: string
  hardwareConcurrency: number | null
  /** Độ phân giải màn hình giả (điểm CSS). null: trang web thấy màn hình thật. */
  screenWidth: number | null
  screenHeight: number | null
  /** Tỉ lệ điểm ảnh (devicePixelRatio) khi giả màn hình. */
  screenScale: number | null
  lang: string
  acceptLang: string
  timezone: string
  proxyId: string | null
  engineVersion: string | null
  createdAt: number
  lastLaunchedAt: number | null
}

/** Những gì trang web đọc được từ hồ sơ, đo bằng cách mở thử nhân với đúng tham số của hồ sơ. */
export interface FingerprintSnapshot {
  measuredAt: number
  engineVersion: string
  userAgent: string
  platform: string
  cores: number | null
  memory: number | null
  gpuVendor: string | null
  gpuRenderer: string | null
  languages: string[]
  timezone: string
}

export interface Group {
  id: string
  name: string
}

export interface Proxy {
  id: string
  protocol: ProxyProtocol
  host: string
  port: number
  username: string | null
  passwordEncrypted: string | null
  lastCheckedAt: number | null
  lastStatus: 'ok' | 'fail' | null
  lastIp: string | null
  lastCountry: string | null
  lastTimezone: string | null
  lastError: string | null
}

export interface Extension {
  id: string
  name: string
  version: string
  /** Thư mục đã giải nén của extension trong thư mục dữ liệu của app. */
  path: string
  createdAt: number
}

export interface RunInfo {
  profileId: string
  pid: number
  cdpPort: number
  cdpUrl: string
  startedAt: number
  /** true: lần mở ẩn để app thao tác (ví dụ nhập cookie), không có cửa sổ. */
  headless: boolean
}

export type NewProfile = { name: string } & Partial<
  Pick<
    Profile,
    | 'groupId'
    | 'notes'
    | 'platform'
    | 'platformVersion'
    | 'brand'
    | 'hardwareConcurrency'
    | 'screenWidth'
    | 'screenHeight'
    | 'screenScale'
    | 'lang'
    | 'acceptLang'
    | 'timezone'
    | 'proxyId'
  >
>
export type ProfilePatch = Partial<
  Pick<
    Profile,
    | 'name'
    | 'groupId'
    | 'notes'
    | 'platform'
    | 'platformVersion'
    | 'brand'
    | 'hardwareConcurrency'
    | 'screenWidth'
    | 'screenHeight'
    | 'screenScale'
    | 'lang'
    | 'acceptLang'
    | 'timezone'
    | 'proxyId'
  >
>
export type ProfileFilter = { search?: string; groupId?: string | null }

export type ProfileView = Profile & {
  run: RunInfo | null
  extensionIds: string[]
  /** Kết quả đo gần nhất, chỉ có khi vẫn khớp tham số hiện tại của hồ sơ. */
  fingerprint: FingerprintSnapshot | null
}
export type ProfileInput = NewProfile & { extensionIds?: string[] }
export type ProfileUpdate = ProfilePatch & { extensionIds?: string[] }
export type ProxyView = Omit<Proxy, 'passwordEncrypted'> & { hasPassword: boolean }
export type NewProxy = {
  protocol: ProxyProtocol
  host: string
  port: number
  username?: string | null
  password?: string | null
}
export type ProxyPatch = Partial<NewProxy>
export type CoreInfo = { engineInstalled: boolean; engineVersion: string; hostPlatform: Platform }
export type ProxyImportResult = {
  created: ProxyView[]
  skipped: number
  errors: { line: number; reason: string }[]
}
export type BulkCreateInput = {
  count: number
  namePattern: string
  startIndex?: number
  groupId?: string | null
  proxyMode?: 'none' | 'unused'
  applyLocale?: boolean
}
export type CookieImportResult = {
  format: 'json' | 'netscape'
  imported: number
  failed: number
  sessionSkipped: number
  errors: { index: number; reason: string }[]
}
export type LocaleApplyResult = {
  updated: number
  skipped: { id: string; name: string; reason: string }[]
}

export interface CapMonsterStatus {
  hasKey: boolean
  /** Có key đã lưu nhưng không giải mã được (ví dụ keychain của máy đổi): cần nhập lại. */
  keyUnreadable: boolean
  /** Extension CapMonster trong thư viện, nếu có. */
  extension: Extension | null
}
