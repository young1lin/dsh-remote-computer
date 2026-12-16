# DSH Remote Computer

**语言：** 本文件是 README 的主版本，用简体中文书写；[English (README_en-US.md)](README_en-US.md) 是次要版本，两者不一致时以本文件为准。仓库里的其余文件（各子项目的 README、`docs/` 下的文档、代码注释）仍为英文。

在任意其他设备上，打开一台机器上**原封不动的 DSH 官方网页**。

你在多台机器上运行 DSH（DeepSeek Harness）。由你自己运行的 **Hub** 保管账号，并决定谁可以打开哪台机器；每台机器通过 **DSH 插件**和一个一次性链接加入。你在浏览器里登录 Hub、选一台机器，然后在那台机器自己的 DSH 页面里工作：Hub 只转发字节，从不改写页面。这台机器不需要开放端口，不需要命令行，也不需要管理员授权命令：它的 gate 主动向 Hub 拨出连接。

```text
browser -- HTTPS / WSS --> your proxy (TLS) --> Hub (accounts, access, the relay)
                                                ^  WSS /tunnel, outbound only
                                                |  gate (inside the DSH Host) -- HTTP / WS --> DSH on loopback
```

**状态。** Hub 0.1.10，插件 0.1.4（已发布到 npm）。Hub、两个 gate、插件和 Web 应用均已实现并有测试覆盖；Hub 和 Rust gate 通过了一轮 25 项检查的[本地生产模拟](docs/implement/gateway-local-sim-2026-12-03.md)，此后插件在真实 DSH 0.2.2-rc.5 上跑过，当前有一条构建运行在一台自建测试服务器上。还没有生产部署，本文不提供任何部署地址；[功能清单](docs/FEATURES.md) 逐项写明哪些功能经过实测、哪些没有。运行 Hub 之前，请先读下面的安全模型。

## 安全模型

- **Hub 以明文读取被转发的流量。** TLS 终止在你的反向代理。Hub 还握有每台已加入机器的 owner 权限：gate 发出的每个请求在这台机器上都以 owner 身份被放行，所以一个被攻破的 Hub 等于所有加入它的机器。请像保护机器本身一样保护 Hub 的主机、数据库和程序文件。页面的端到端加密没有做。
- **同一个源（origin）。** Hub 的 Web 应用和每台机器的页面共用一个源，因此共用同一份浏览器 cookie 和存储。在机器 cookie 的有效期内（最长 12 小时；受信任的设备到信任结束，最长 7 天），在一台已打开机器的页面里运行的脚本，可以操控这个浏览器打开的其他机器。有了域名之后，才能恢复成每台机器一个独立的源（见[架构文档](docs/ARCHITECTURE.md)第 2 节）。
- **账号与第二验证因素。** 密码（Argon2id）加验证器应用或通行密钥（passkey）；两者都没有的账号，除了开启其中之一以外什么都做不了。邀请链接用来注册通行密钥，或者由签发人选择，让被邀请人在链接里设置密码（Hub 的源只有 IP 地址时走这条路，因为浏览器在这种情况下不创建通行密钥）。打开一台机器、修改验证因素以及每个管理员操作，都要求一次新的验证；用第二验证因素完成的登录本身，就算作登录后一分钟内第一次打开机器的验证。访问权限按“账号 × 机器”授予，没有权限等级。验证对话框里有“信任此设备 7 天”的勾选项（默认勾选）：七天内在这台设备上打开机器不再询问。“登录安全”页的“登录会话”卡片列出账号的每一处登录（浏览器、登录 IP、最近使用的 IP 和时间），可以把别的设备下线。
- **验证器密钥只有本人知道。** 验证器应用（TOTP）的密钥只在本人设置时显示一次，之后用 AES-256-GCM 封存再入库，钥匙放在数据库之外的文件里（`DRC_SECRETS_KEY_FILE`）：数据库本身、它的转储和备份里都没有能算出验证码的东西。网页、命令行和管理员都读不到密钥，只能重置它（`dsh-remote-hub account totp <name> --clear`，有审计记录）。所以只拿到数据库，进不了别人的账号。一个人可以有多台设备，每台一个通行密钥；本人验证身份后可以移除自己的任何一个，Hub 不允许删掉最后一个可用的登录方式。要知道的边界：同时拿到钥匙文件和数据库的人仍然算得出验证码，Hub 主机的 root 也读得到钥匙；验证器应用本质上是共享密钥，通行密钥才是 Hub 只握有公钥的那一种因素。
- **拒绝是明确的。** 异源的 Origin、过期的访问权限、用过的验证、失败的票据，都带着各自的错误码被拒绝，从不悄悄降级。
- **远端内容是不可信输入**，对隧道编解码器、Hub 和插件都是如此。对端、浏览器或者被转发的页面发来的任何东西都不是指令。

信任边界、登录规则、gate 的准入和各项限制见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)；Hub 与 gate 之间的线路契约见 [protocol/page-tunnel-v0.md](protocol/page-tunnel-v0.md)。

## 插件如何连接本机的 DSH：读取内存中的令牌

**插件从它自己运行所在的 DSH 进程的内存里读取 DSH 的启动令牌（launch token），并在本机用它认证远程连接转发过来的请求。** 安装之前，请了解这意味着什么：

- 插件运行在 DSH Host 进程内部。在已安装的 DSH 0.2.2-rc.5 上，插件通过 DSH 自己的连接服务（`connection.authenticatedUrl()`）在进程内取得本次启动的令牌，gate 用它签发 DSH 的官方 cookie。于是经 Hub 转发过来的请求，在本机被 DSH 当作来自回环地址的 owner 请求接受，远程浏览器因此能用上官方页面。
- **在插件手里，令牌只存在于内存。** 每次签发 cookie 时都会重新读取，它唯一的用途是向本机的 DSH 发出签发 cookie 的回环请求。插件不从文件、启动参数或环境变量里读取令牌；令牌不进入任何日志、错误信息、命令行和网络应答，也不离开这台机器。DSH 自己默认会在启动时把令牌打印在启动行里，并把这个 URL 交给默认浏览器；那是 DSH 的行为，不是插件的。远程浏览器拿到的只是它在 Hub 的登录会话：令牌和官方 cookie 都不会交给它。
- 在 DSH 0.2.3-alpha 及以上版本（连接服务带有认证注册表的 DSH）上走另一条路，插件不读取令牌：它向 DSH 的认证注册表登记一个认证提供方，gate 发送一个每个进程随机生成的私有请求头，由这个提供方换回 owner 身份。
- 这也是安全模型第一条成立的原因：每个被转发的请求都以 owner 身份被放行，所以一个被攻破的 Hub 等于所有已加入机器的 owner 权限。

作为参考实现和测试夹具的 Rust gate `dsh-gate` 是独立进程，不走这条路：它启动 DSH 时从 DSH 打印的启动行里取得令牌；或者接入一个已在运行的 DSH（`--upstream`）时，从 `--token-file` 指定的令牌文件里读取；令牌同样不进入任何输出。细节见[插件的 README](packages/dsh-plugin/README.md)。

## 仓库结构

| 部分 | 位置 | 是什么 |
| --- | --- | --- |
| Hub | `crates/hub` | `dsh-remote-hub`：账号及其管理员、会话、第二验证因素、设备允许列表、机器授权、一次性票据、审计记录、页面隧道和内嵌的 Web 应用；通过 `DRC_PG_URL` 连接 PostgreSQL |
| 协议 crate | `crates/drc-protocol`、`crates/page-tunnel` | hello 和心跳帧；page-tunnel/0 的编解码器；各自带有兼容性向量 |
| 设备身份 | `crates/drc-client-core` | `identity.json` 和带签名的 hello 凭据，Rust 实现 |
| Rust gate | `crates/gate` | `dsh-gate`：隧道机器端的独立二进制程序，用作参考实现和测试夹具 |
| TypeScript gate | `packages/drc-client-ts`、`packages/drc-gate` | 设备密钥和 hello 凭据，以及作为库、由插件打包的 gate |
| 插件 | `packages/dsh-plugin` | DSH 插件：运行 gate 的 Host 半边，以及它自己的页面 |
| Web 应用 | `apps/web` | Hub 的浏览器客户端（Vite、React、TypeScript），内嵌进 Hub 二进制 |
| 部署 | `deploy/` | Hub 的服务配置示例（systemd、Caddy、PostgreSQL）：只是示例；测试服务器上的安装和回滚脚本不在本仓库里 |
| 文档 | `docs/`、`protocol/` | 架构、功能、设计文档和带日期的实现记录 |

## 环境要求

- Rust stable，edition 2024（1.85 或更高；在 1.98.1 上编写）；Hub 需要 PostgreSQL。
- Node 22 或更高，以及 pnpm 11。每个 TypeScript 项目都固定了 `packageManager`，`corepack enable` 会自动选对版本。
- Python 3.12 或更高，验证脚本的文档门禁要用。

## 构建并运行 Hub

Hub 在编译时内嵌 Web 应用，所以要先构建它；没有 `apps/web/dist` 时，Hub 只提供一个占位页。

```sh
cd apps/web && pnpm install --frozen-lockfile && pnpm build && cd ../..
cargo build --release -p dsh-remote-hub
```

Hub 需要一个 PostgreSQL 数据库，并在启动时自己应用表结构（`crates/hub/migrations/0001_init.sql`）。用 `DRC_PG_URL` 把数据库地址交给它（环境变量，或者工作目录下的 `.env`），用 `DRC_SECRETS_KEY_FILE` 指定一个密钥文件：Hub 用它把每个账号的验证器应用密钥（TOTP）加密后存进数据库，数据库本身和备份里都没有能算出验证码的东西。文件不存在时 Hub 会生成一个（32 字节随机数，只有运行它的用户能读），之后绝不改写；丢了它，所有账号都得重新绑定验证器，所以它要和数据库备份放在一起保管。配了数据库却没有指定钥匙文件时，Hub 拒绝启动；从旧版本升级时，库里已有的明文密钥会在第一次启动时一次性封存。最后告诉它浏览器访问它时用的源：

```sh
DRC_PG_URL=postgresql://drc:<password>@127.0.0.1:5432/drc \
DRC_SECRETS_KEY_FILE=/var/lib/dsh-remote-hub/secrets.key \
  ./target/release/dsh-remote-hub --bind 127.0.0.1:50590 --public-origin https://hub.example
./target/release/dsh-remote-hub account add <name>   # prints a one-time invitation link (15 minutes): a passkey to register,
                                                   # or, with the word "password", a password the person sets at the link
```

第一个账号就是管理员。浏览器应当经由一个转发 WebSocket 和客户端地址的反向代理、通过 TLS 访问 Hub：[deploy/hub-service.md](deploy/hub-service.md) 给出了完整示例和每一项设置。完整命令行见 `dsh-remote-hub --help`。

## 加入一台机器

在 Hub 的**添加机器**页面创建一次性链接。在那台机器上安装插件，把链接粘贴到插件的 **Remote Computer** 页面；确认链接指向的 Hub，把插件显示的验证码和 Hub 的添加机器页面上的验证码比对一致，这台机器就会列在签发链接的账号名下。

安装插件：用 DSH 自己的 `plugin add` 从 npm 把它装进你的 profile（`dsh web` 的 profile 叫 `web`），再在 DSH 的 Plugins 页面打开它：

```sh
dsh plugin --profile web add @young1lin/dsh-remote-computer
```

也可以从源码构建 tarball（在 `.local/dist` 下），用同一个 `plugin add` 安装这个 tarball：

```sh
cd packages/dsh-plugin && pnpm install --frozen-lockfile && pnpm pack:tgz   # the tarball, under .local/dist
```

插件声明支持 DSH 0.2.1 及以上，实际验证过的是 0.2.2-rc.5；它的设置、状态和它自己的安全模型见 [packages/dsh-plugin/README.md](packages/dsh-plugin/README.md)。Rust gate `dsh-gate` 可以用命令行做同样的事，供测试和参考：`cargo run -p dsh-gate -- join <link>`。

## 验证

门禁不安装依赖。新克隆的仓库先给四个 TypeScript 项目各装一次（CI 也是这样做的），否则 TypeScript 的四道门禁会因为找不到 `tsc` 而失败：

```sh
for project in packages/drc-client-ts packages/drc-gate apps/web packages/dsh-plugin; do (cd "$project" && pnpm install --frozen-lockfile); done
node scripts/verify-all.mjs            # every gate, one after another, no retry
node scripts/verify-all.mjs --only docs
```

六道门禁：docs、client-ts、gate、web、plugin、rust。Hub 里依赖 PostgreSQL 的测试需要 `DRC_PG_URL`；没有它时会打印 `skipped`，那不算持久化通过。每次运行的日志写在 `.local/verify/<timestamp>/` 下。[CI](.github/workflows/verify.yml) 在 GitHub 上运行同一个脚本，并且已经在 GitHub 的 runner 上通过。

## 文档

1. [架构](docs/ARCHITECTURE.md)和[功能清单](docs/FEATURES.md)。
2. [最终方案](docs/designs/gateway-final-2026-12-03.md)及其决策，以及 [page-tunnel 契约](protocol/page-tunnel-v0.md)。
3. [docs/implement/](docs/implement/) 下带日期的实现记录，每一篇都写明跑了什么、没跑什么。
4. [AGENTS.md](AGENTS.md)和[项目技能](docs/SKILLS.md)，即本仓库的工作规则。

## 许可证

AGPL-3.0-only；见 [LICENSE](LICENSE)。Hub 是 0.1.10（独立的发布线，tag 为 `v0.1.10`），插件是 0.1.4（发布在 npm 上，tag 为 `plugin-v0.1.4`），其余 crate 和包是 0.1.0。DSH 是独立产品，不属于本仓库；插件声明了它运行所需的 DSH 版本。

## 贡献与问题反馈

见 [CONTRIBUTING.md](CONTRIBUTING.md)。安全问题请按 [SECURITY.md](SECURITY.md) 处理。
