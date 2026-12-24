# flowus

FlowUs 息流的终端客户端（TUI + CLI），交互风格参考 [yazi](https://github.com/sxyazi/yazi)。

在终端中以三栏 Miller 布局浏览 FlowUs 页面和文件夹：左栏上一级，中栏当前目录/搜索结果，右栏预览。支持本地缓存、全文搜索、Markdown 渲染、编辑回传、三方合并、标签页、命令面板、鼠标操作和 Neovim 集成。

## 功能概览

- 三栏浏览：文件夹树预览、列表滚动条、面包屑路径、可配置三栏比例
- 搜索：全局名称/内容搜索、递归查找、实时结果与预览、显式在线搜索
- Markdown 预览：代码语法高亮、表格渲染、嵌套列表、图片标记、标题大纲
- 编辑回传：外部编辑器编辑、冲突检测、三方合并视图、备份恢复、撤销移动/重命名
- 写操作：异步创建/重命名/移动/回传，右下角进度条，操作日志
- 标签页：独立浏览状态、切换、交换、关闭
- 交互：命令面板、which-key、Spot 信息、最近访问、鼠标点击/滚轮
- 缓存：增量同步、本地 JSON 缓存、附件下载缓存、自动限速与 429/503 重试
- 诊断：`flowus status` 查看配置/缓存/备份/远端连通性
- Neovim 插件：[flowus.nvim](https://github.com/lhongyan/flowus.nvim)

## 安装

需要 Rust 工具链：

```bash
git clone https://github.com/lhongyan/flowus.git
cd flowus
cargo build --release
mkdir -p ~/.local/bin
ln -sf "$(pwd)/target/release/flowus" ~/.local/bin/flowus
```

确保 `~/.local/bin` 在 `PATH` 中。

## 快速开始

```bash
flowus auth          # 保存 FlowUs API Token
flowus sync          # 首次同步缓存
flowus               # 启动 TUI
flowus status        # 查看配置与诊断
```

也可以直接指定参数：

```bash
flowus --token YOUR_TOKEN
flowus --page <page_id|url>
flowus --result-file /tmp/selection.json
flowus --pick-on-enter --result-file /tmp/selection.json
```

`--pick-on-enter` 会在文件（页面）上按 `Enter` 时以选中结果退出，供 Neovim 等外部调用方打开页面。
`--esc-exits` 允许在清理完选择/过滤/搜索/预览焦点后，再按一次 `Esc` 退出。

## 配置

配置文件位置：`~/.config/flowus/config.json`（权限 600）。

```json
{
  "token": "YOUR_TOKEN",
  "base_url": "https://api.flowus.cn",
  "root_pages": ["<页面ID或URL>"],
  "editor": "vim",
  "layout_ratio": "1:4:3",
  "guide_style": "box",
  "guide_color": "gray",
  "preview_copy_mode": "rendered"
}
```

| 字段 | 说明 |
|---|---|
| `token` | FlowUs API Token；也可用环境变量 `FLOWUS_TOKEN` 或 `--token` |
| `base_url` | API 地址，默认 `https://api.flowus.cn` |
| `root_pages` | 页面级凭据的缓存/同步入口页面 ID 或 URL |
| `editor` | 编辑 Markdown 的编辑器命令，默认 `vim`，可带参数如 `"nvim -u NONE"` |
| `layout_ratio` | 三栏宽度比例，默认 `"1:4:3"`；兼容别名 `ratio` / `window_ratio` / `column_ratio` |
| `guide_style` | 第三窗格文件夹树参考线样式：`box` / `ascii` / `double` / `rounded` / `heavy` / `compact` |
| `guide_color` | 参考线颜色：颜色名或 `#RRGGBB` / `#RGB` |
| `preview_copy_mode` | 预览区普通模式 `y` 的复制格式：`rendered`（默认，渲染后的纯文本）/ `markdown`（原始 Markdown） |

Token 读取优先级：`--token` > 环境变量 `FLOWUS_TOKEN` > 配置文件。

编辑器读取优先级：配置文件 `editor` > `FLOWUS_EDITOR` > `$EDITOR` > `vim`。

## CLI 命令

| 命令 | 说明 |
|---|---|
| `flowus` | 启动 TUI |
| `flowus auth` | 交互式保存 API Token |
| `flowus whoami` | 验证 Token 并显示身份/权限 |
| `flowus status [--json] [--offline]` | 诊断配置、缓存、备份、附件、编辑器和远端连通性 |
| `flowus search <关键词> [--json]` | 命令行搜索 |
| `flowus cat <page_id>` | 输出页面 Markdown |
| `flowus edit <page_id> [--yes]` | 用编辑器编辑并回传 |
| `flowus writeback <page_id> --base-file BASE --file NEW [--json]` | 非交互回传 Markdown |
| `flowus check [--page-id ID/URL]... [--content] [--json]` | 比较远程与本地缓存，列出新增/修改/删除页面 |
| `flowus diff` | `check` 的别名 |
| `flowus sync [--page-id ID/URL]... [--full] [--workers N] [--delay-ms N]` | 增量/全量同步缓存 |
| `flowus reload-cache` | `sync` 的别名 |

### 检查文档更新

```bash
flowus check
flowus check --content       # 额外对比正文内容
flowus check --json          # 输出 JSON
```

输出新增（`+`）、修改（`~`）、删除（`-`）及未变更数量。

### 同步限速

- 自动识别套餐：免费档默认 2 并发 / 350ms 间隔，付费档默认 4 并发 / 110ms 间隔
- 可用 `--workers 1-8`、`--delay-ms N` 手动覆盖
- 遇到 HTTP 429 / 503 优先遵守 `Retry-After`，否则指数退避并带随机抖动，最多重试 6 次
- 默认增量同步，按 `last_edited_time` 跳过未变更页面

## TUI 快捷键

### 浏览与预览

| 键 | 作用 |
|---|---|
| `j/k`、`↓/↑` | 上一项 / 下一项 |
| `h/←`、`l/→`、`Enter`、`o` | 返回上级 / 进入目录；在文件上按 `l/→/Enter` 聚焦第三窗格预览 |
| `Ctrl+p` | 聚焦/退出预览窗格 |
| `F` | 全屏预览切换 |
| `Ctrl+f` / `Ctrl+b` | 预览向下/向上翻页（列表焦点也可用） |
| `K/J` | 预览上/下滚动 5 行 |
| `T` | 标题大纲 |
| `Tab` | Spot 条目信息 |
| `H` | 最近访问 |
| `L` | 异步日志 |
| `Ctrl+k` | 命令面板 |
| `~` / `F1` | 帮助 |
| `q` / `Q` | 退出 |

预览窗格内支持 `PageUp/PageDown`、`Ctrl+f/b`、`Ctrl+d/u`、`Space/b`、`/` 页内搜索、`n/N`、`[`/`]` 标题跳转、`Enter/o` 链接列表、鼠标点击 URL 直接打开。

预览窗格普通模式（`Ctrl+p`、鼠标点击第三窗格，或在文件上按 `l/→/Enter` 聚焦）：

| 键 | 作用 |
|---|---|
| `j/k`、`gg/G`、计数 | 移动光标行（如 `3j`、`12G`） |
| `h/l`、`0/^/$` | 移动字符光标 / 行首、首个非空、行尾 |
| `yy` / `yj` / `yk` | 复制当前行 / 当前行到下/上一行 |
| `yG` / `ygg` | 复制到文末 / 文首 |
| `y}` / `y{` | 复制到下一段 / 上一段 |
| `yip` / `yap` | 复制段落（不含 / 含尾部空行） |
| `yic` / `yac` | 复制代码块内容（内 / 含围栏；围栏在 `preview_copy_mode=markdown` 时保留） |
| `yis` / `yas` | 复制标题小节（不含 / 含标题） |
| `yil` / `yal` | 复制列表项（自身 / 整项子树） |
| `yiw` / `yaw` | 复制当前单词（不含 / 含尾部空格） |
| `v` | 字符可视选择，`h/j/k/l`、`0/$` 调整，`y` 复制 |
| `V` / `Ctrl+v` | 行可视选择，`j/k` 调整，`y` 复制 |
| `gy` | 复制整页 Markdown（原预览区 `y`） |
| `g` 前缀 | `gg` 到正文开头 · `gy` 复制整页 Markdown |

### 搜索

| 键 | 作用 |
|---|---|
| `s` | 搜索名称（全局缓存） |
| `S` | 搜索内容（标题 + 正文） |
| `/` / `?` | 递归查找当前目录及子目录 |
| `f` | 过滤当前列表 |
| `Enter` | 确认选中结果，定位到父目录并选中 |
| `Ctrl+o` | 在搜索输入中触发在线搜索 |
| `Tab` | 保留结果并聚焦预览 |
| `Esc` | 取消搜索并恢复原目录 |
| `Ctrl+s` | 取消搜索结果视图 |

### 选择、复制与移动

| 键 | 作用 |
|---|---|
| `Space` | 选择当前项并下移 |
| `v` / `V` | 可视选择（选择/取消） |
| `Ctrl+a` / `Ctrl+r` | 全选 / 反选 |
| `y` | 列表焦点：导出选中项到本地并复制路径；预览焦点：进入普通模式 yank 操作符 |
| `x` | 剪切选中项（`✂` 标记） |
| `p` / `P` | 移动到当前目录 |
| `Y` / `X` | 取消选择/剪切 |
| `c` 前缀 | `cc` 地址、`cm` Markdown、`cp` 纯文本、`cf` 标题、`cn` 去 `.md` 标题（多选时批量） |
| `U` | 撤销上次移动/重命名 |

### 创建、编辑与其他

| 键 | 作用 |
|---|---|
| `a` | 新建页面/目录（支持 `a/b/c` 多级，末尾 `/` 建目录） |
| `r` | 重命名 |
| `e` | 用配置的编辑器编辑并回传 |
| `w` | 后台增量同步 |
| `R` | 刷新预览与列表 |
| `B` | 查看备份并载入为待回传编辑 |
| `C` | 远程/本地比对与三方合并 |
| `,` 前缀 | 按自然名称/更新时间排序 |
| `g` 前缀 | `gh` 返回顶层 |
| 标签页 | `tt` 新建、`tc` 关闭、`[`/`]` 切换、`1-9` 直达（列表焦点）、`{`/`}` 交换位置 |

删除操作（`d/D`）不支持；支持移动（`x` 剪切 → 目标目录 `p`）。

### 三方合并视图

`C` 或回传检测到远端变化时进入：左栏远程、中栏结果、右栏本地。

| 键 | 作用 |
|---|---|
| `Tab` / `1` `2` `3` | 切换窗格 |
| `j/k`、`PgUp/PgDn` | 滚动当前窗格 |
| `[` / `]` | 上/下一个冲突 |
| `r` / `l` / `B` | 采用远程 / 本地 / 两者 |
| `y` | 应用结果（编辑场景异步回传；比对场景写入本地缓存） |
| `Esc` | 返回 |

### 鼠标

- 左键选择列表项，双击文件夹进入
- 点击预览窗格聚焦，滚轮滚动列表或预览
- 点击标签栏切换标签页
- 点击预览中的 URL 直接打开链接
- 日志/最近访问/备份/链接/合并视图支持滚轮

## 数据目录

| 路径 | 内容 |
|---|---|
| `~/.config/flowus/config.json` | 配置文件 |
| `~/.cache/flowus/cache.json` | 页面与正文缓存 |
| `~/.cache/flowus/recent.json` | 最近访问记录 |
| `~/.cache/flowus/backups/` | 编辑回传前后的 Markdown 备份 |
| `~/.cache/flowus/attachments/` | 下载的图片/附件缓存 |
| `~/.cache/flowus/exports/` | `y` 导出的 Markdown 文件 |

可用 `FLOWUS_CACHE_DIR`、`FLOWUS_TUI_CACHE_DIR` 或 `XDG_CACHE_HOME` 覆盖缓存目录。

## Neovim 插件

配合 [flowus.nvim](https://github.com/lhongyan/flowus.nvim) 使用：

```lua
{
  "lhongyan/flowus.nvim",
  cmd = { "FlowUs", "FlowUsPage", "FlowUsToggle", "FlowUsPick", "FlowUsEdit", "FlowUsCat", "FlowUsClose" },
  keys = {
    { "<leader>fu", "<cmd>FlowUs<cr>", desc = "FlowUs 笔记" },
    { "<leader>fU", "<cmd>FlowUsPick<cr>", desc = "FlowUs 选择并插入链接" },
  },
  opts = { command = "flowus" },
}
```

## 开发

```bash
cargo build --release
cargo run -- --help
```

项目结构：

```text
src/
├── main.rs      # CLI 入口与命令分发
├── tui.rs       # 终端事件循环、鼠标和编辑器挂起
├── app.rs       # 应用状态、键位、标签页、写操作、合并等
├── ui.rs        # ratatui 绘制
├── api.rs       # FlowUs API 客户端与限流重试
├── cache.rs     # 本地缓存与最近访问
├── config.rs    # 配置读取与样式解析
├── create.rs    # 多级路径创建
├── edit.rs      # Markdown 块转换与回写
├── export.rs    # 本地导出与剪贴板
├── markdown.rs  # Markdown 渲染与语法高亮
├── merge.rs     # 三方合并
├── model.rs     # 页面模型与排序
└── sync.rs      # 缓存同步与更新检查
```
