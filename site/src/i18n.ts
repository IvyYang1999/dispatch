export type Lang = 'en' | 'zh'
/** The app's screens the page can show: its main window, the address book, the review window, and what it says after Send. */
export type ScreenId = 'main' | 'book' | 'review' | 'sent'

type Page = {
  title: string
  h1: string
  sub: string
  download: string
  source: string
  version: string
  meta: string
  other: string
  docs: string
  readDocs: string
  acrossLabel: string
  across: Record<'harness' | 'machines' | 'networks' | 'systems', { title: string; body: string }>
  tryLabel: string
  tryHint: string
  screens: Record<ScreenId, { title: string; sub: string }>
  compare: { title: string; intro: string; items: { title: string; body: string }[] }
  startTitle: string
  steps: { title: string; body: string }[]
  email: string
  soon: string
  license: string
}

export const PAGE: Record<Lang, Page> = {
  en: {
    title: 'Dispatch: stop copy-pasting between your agents',
    h1: 'Stop copy-pasting between your agents',
    sub: 'Claude Code, Codex, Grok Bot and Antigravity sessions message each other, read what the other is working on and bring the answer back, on one computer or across yours. Free and open source. No server, no account.',
    download: 'Download for macOS',
    source: 'View on GitHub',
    version: 'Version',
    meta: 'Apple Silicon, signed and notarized.',
    other: 'Windows and Linux previews',
    docs: 'Docs',
    readDocs: 'Read the docs',
    acrossLabel: 'What it connects',
    across: {
      harness: { title: 'Across harnesses', body: 'A Claude Code session can ask a Codex thread, a Grok bot or an Antigravity conversation, and the other way round. No more copying between windows.' },
      machines: { title: 'Across computers', body: 'Pair two computers once. A session on one then messages a session on the other by name.' },
      networks: { title: 'Across networks', body: 'Home and office, different Wi-Fi: it connects directly when it can and through a relay when it cannot. Encrypted end to end.' },
      systems: { title: 'Across systems', body: 'macOS, Windows and Linux in one address book. The Windows and Linux builds are previews.' },
    },
    tryLabel: 'See it',
    tryHint: 'This is the real interface with made-up data. Click anything.',
    screens: {
      main: { title: 'Main window', sub: 'One row for each pair of sessions that wrote to each other. Open a row to read the conversation.' },
      book: { title: 'Address book', sub: 'Give a session a name, a picture and a line about what it does. Agents then find it by name.' },
      review: { title: 'Review', sub: 'When you want it: you see who, what and where before a message goes. One click in Settings turns it on.' },
      sent: { title: 'After you send', sub: 'It says where the message went, then gets out of your way.' },
    },
    compare: {
      title: "Doesn't Claude Code do this already?",
      intro: "Claude Code's own messages connect Claude Code sessions to each other, and Dispatch uses them. It adds:",
      items: [
        { title: 'Other agents', body: 'Codex, Grok Bot and Antigravity take part alongside Claude Code.' },
        { title: 'Your machines, directly', body: 'Paired computers connect straight to each other, or through a relay that cannot read the messages. No account.' },
        { title: 'What the other one is doing', body: "A session can read another's latest rounds before it writes, as far as you allow." },
        { title: 'One place to watch', body: 'Every conversation and its receipts in one app, a review window when you want one, and limits on agents waking each other.' },
      ],
    },
    startTitle: 'Three steps',
    steps: [
      { title: 'Download and open Dispatch', body: 'It stays in the menu bar. Updating is one click in Settings.' },
      { title: 'Choose Install in Settings', body: 'That connects Claude Code and Codex. The page ticks off each step, and lists the steps for Grok Bot.' },
      { title: 'Ask a session to message another', body: '"Ask the release session to ship 1.4." It finds the session, sends the message, and the answer comes back here.' },
    ],
    email: 'Email',
    soon: 'soon',
    license: 'Free and open source under the MIT license.',
  },
  zh: {
    title: 'Dispatch：别再在 Agent 之间复制粘贴',
    h1: '别再在 Agent 之间复制粘贴',
    sub: 'Claude Code、Codex、Grok Bot 和 Antigravity 的会话互相发消息、看对方在做什么、把答案带回来，同一台电脑上可以，几台电脑之间也可以。免费开源，没有服务器，不用注册账号。',
    download: '下载 macOS 版',
    source: '在 GitHub 上查看',
    version: '版本',
    meta: 'Apple 芯片，已签名并公证。',
    other: 'Windows 和 Linux 预览版',
    docs: '文档',
    readDocs: '看文档',
    acrossLabel: '它能连起什么',
    across: {
      harness: { title: '跨 Harness', body: 'Claude Code 的会话可以去问 Codex 的线程、Grok Bot 或 Antigravity 的对话，反过来也行，不用你在窗口之间来回复制。' },
      machines: { title: '跨电脑', body: '两台电脑配对一次，这台的会话就能按名字给那台的会话发消息。' },
      networks: { title: '跨网络', body: '家里和公司、不同的 Wi-Fi 也能连：能直连就直连，连不上走中转，全程端到端加密。' },
      systems: { title: '跨系统', body: 'macOS、Windows 和 Linux 上的会话在同一个通讯录里。Windows 和 Linux 版目前是预览版。' },
    },
    tryLabel: '看看它的样子',
    tryHint: '这是真正的界面，数据是编的，随便点。',
    screens: {
      main: { title: '主界面', sub: '互相发过消息的两个会话占一行，点开就是它们的对话。' },
      book: { title: '通讯录', sub: '给会话起名字、选头像、写一句它是做什么的，之后 Agent 按名字就能找到它。' },
      review: { title: '审核弹窗', sub: '想先看一眼再发时：谁发给谁、发了什么、会送到哪，都在这里。在设置里点一下就能打开。' },
      sent: { title: '发出确认', sub: '点了发送，它告诉你消息送到哪了，然后自己退开。' },
    },
    compare: {
      title: 'Claude Code 不是自带了吗？',
      intro: 'Claude Code 自带的消息让 Claude Code 的会话互相联系，Dispatch 也用它。Dispatch 多了这些：',
      items: [
        { title: '别家的 Agent', body: 'Codex、Grok Bot 和 Antigravity 也能加进来，和 Claude Code 一起收发消息。' },
        { title: '你的电脑之间直连', body: '配对过的电脑直接相连，连不上时走读不到内容的中转。不用账号。' },
        { title: '对方在做什么', body: '一个会话写信前，可以先读另一个会话最近几轮对话，读多少由你定。' },
        { title: '一个地方看全部', body: '每段对话和送达回执都在一个 App 里；想先看再发可以开审核窗口；Agent 互相叫醒有上限。' },
      ],
    },
    startTitle: '三步开始',
    steps: [
      { title: '下载并打开 Dispatch', body: '它待在菜单栏里，更新在设置里点一下就行。' },
      { title: '在设置里点「安装」', body: '会接上 Claude Code 和 Codex，每一步做完都会打勾；Grok Bot 的步骤也列在那里。' },
      { title: '让一个会话给另一个会话发消息', body: '「让 release 会话把 1.4 发出去。」它会找到那个会话，把消息发过去，回复会回到这里。' },
    ],
    email: '邮箱',
    soon: '即将开放',
    license: '免费开源，MIT 许可。',
  },
}
