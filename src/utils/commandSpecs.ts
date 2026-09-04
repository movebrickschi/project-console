/** A flag or subcommand offered after a known program. */
export interface CommandOptionSpec {
  token: string;
  description: string;
}

/** Built-in knowledge for common remote-shell programs. */
export interface CommandSpec {
  name: string;
  description: string;
  flags: readonly CommandOptionSpec[];
  subcommands?: readonly CommandOptionSpec[];
}

export const COMMAND_SPECS: readonly CommandSpec[] = [
  {
    name: "tail",
    description: "输出文件末尾",
    flags: [
      { token: "-f", description: "跟随文件增长持续输出" },
      { token: "-n", description: "输出末尾 N 行，如 -n 100" },
      { token: "-r", description: "倒序输出" },
      { token: "-q", description: "多个文件时不打印文件名" },
      { token: "-v", description: "始终打印文件名" },
    ],
  },
  {
    name: "head",
    description: "输出文件开头",
    flags: [
      { token: "-n", description: "输出开头 N 行" },
      { token: "-c", description: "输出开头 N 字节" },
      { token: "-q", description: "多个文件时不打印文件名" },
    ],
  },
  {
    name: "ls",
    description: "列出目录内容",
    flags: [
      { token: "-l", description: "长格式，含权限和大小" },
      { token: "-a", description: "显示隐藏文件" },
      { token: "-h", description: "人类可读的文件大小" },
      { token: "-t", description: "按修改时间排序" },
      { token: "-R", description: "递归列出子目录" },
      { token: "-1", description: "每行一个文件" },
    ],
  },
  {
    name: "cd",
    description: "切换工作目录",
    flags: [{ token: "-", description: "回到上一次的目录" }],
  },
  {
    name: "cat",
    description: "打印文件内容",
    flags: [
      { token: "-n", description: "显示行号" },
      { token: "-A", description: "显示不可见字符" },
      { token: "-s", description: "压缩连续空行" },
    ],
  },
  {
    name: "less",
    description: "分页查看文件",
    flags: [
      { token: "-N", description: "显示行号" },
      { token: "-S", description: "过长行不折行" },
      { token: "-i", description: "搜索忽略大小写" },
    ],
  },
  {
    name: "more",
    description: "分页查看文件",
    flags: [],
  },
  {
    name: "grep",
    description: "搜索文本",
    flags: [
      { token: "-i", description: "忽略大小写" },
      { token: "-r", description: "递归搜索目录" },
      { token: "-n", description: "显示行号" },
      { token: "-v", description: "反向匹配" },
      { token: "-E", description: "扩展正则" },
      { token: "-l", description: "只列出匹配的文件名" },
      { token: "-c", description: "统计匹配行数" },
    ],
  },
  {
    name: "find",
    description: "查找文件",
    flags: [
      { token: "-name", description: "按文件名匹配" },
      { token: "-type", description: "按类型过滤，f 文件 d 目录" },
      { token: "-mtime", description: "按修改天数过滤" },
      { token: "-maxdepth", description: "限制递归深度" },
    ],
  },
  {
    name: "cp",
    description: "复制文件或目录",
    flags: [
      { token: "-r", description: "递归复制目录" },
      { token: "-i", description: "覆盖前确认" },
      { token: "-a", description: "归档模式，保留属性" },
      { token: "-v", description: "显示复制过程" },
    ],
  },
  {
    name: "mv",
    description: "移动或重命名",
    flags: [
      { token: "-i", description: "覆盖前确认" },
      { token: "-n", description: "不覆盖已有文件" },
      { token: "-v", description: "显示移动过程" },
    ],
  },
  {
    name: "rm",
    description: "删除文件或目录",
    flags: [
      { token: "-r", description: "递归删除目录" },
      { token: "-f", description: "强制删除，不提示" },
      { token: "-i", description: "删除前确认" },
      { token: "-v", description: "显示删除过程" },
    ],
  },
  {
    name: "mkdir",
    description: "创建目录",
    flags: [
      { token: "-p", description: "创建中间目录" },
      { token: "-m", description: "指定权限" },
      { token: "-v", description: "显示创建过程" },
    ],
  },
  {
    name: "chmod",
    description: "修改权限",
    flags: [
      { token: "-R", description: "递归应用到目录" },
      { token: "-v", description: "显示变更" },
    ],
  },
  {
    name: "chown",
    description: "修改所有者",
    flags: [
      { token: "-R", description: "递归应用到目录" },
      { token: "-v", description: "显示变更" },
    ],
  },
  {
    name: "ln",
    description: "创建链接",
    flags: [
      { token: "-s", description: "创建符号链接" },
      { token: "-f", description: "强制覆盖" },
    ],
  },
  {
    name: "ps",
    description: "查看进程",
    flags: [
      { token: "-ef", description: "完整格式列出全部进程" },
      { token: "-u", description: "按用户列出" },
      { token: "aux", description: "BSD 风格列出全部进程" },
    ],
  },
  {
    name: "kill",
    description: "向进程发信号",
    flags: [
      { token: "-9", description: "强制结束（SIGKILL）" },
      { token: "-15", description: "优雅结束（SIGTERM）" },
      { token: "-l", description: "列出信号名称" },
    ],
  },
  {
    name: "df",
    description: "查看磁盘占用",
    flags: [
      { token: "-h", description: "人类可读的容量" },
      { token: "-T", description: "显示文件系统类型" },
    ],
  },
  {
    name: "du",
    description: "查看目录占用",
    flags: [
      { token: "-h", description: "人类可读的容量" },
      { token: "-s", description: "只显示合计" },
      { token: "-d", description: "限制深度" },
    ],
  },
  {
    name: "free",
    description: "查看内存",
    flags: [{ token: "-h", description: "人类可读的容量" }],
  },
  {
    name: "ssh",
    description: "远程登录",
    flags: [
      { token: "-i", description: "指定私钥文件" },
      { token: "-p", description: "指定端口" },
      { token: "-l", description: "指定登录用户" },
      { token: "-v", description: "详细日志" },
    ],
  },
  {
    name: "scp",
    description: "远程复制文件",
    flags: [
      { token: "-r", description: "递归复制目录" },
      { token: "-P", description: "指定端口" },
      { token: "-i", description: "指定私钥文件" },
    ],
  },
  {
    name: "rsync",
    description: "同步文件",
    flags: [
      { token: "-a", description: "归档模式" },
      { token: "-v", description: "显示过程" },
      { token: "-z", description: "传输时压缩" },
      { token: "-P", description: "显示进度并支持续传" },
    ],
  },
  {
    name: "curl",
    description: "发起 HTTP 请求",
    flags: [
      { token: "-o", description: "把响应写到文件" },
      { token: "-I", description: "只取响应头" },
      { token: "-L", description: "跟随重定向" },
      { token: "-X", description: "指定方法，如 GET/POST" },
      { token: "-H", description: "添加请求头" },
    ],
  },
  {
    name: "wget",
    description: "下载文件",
    flags: [
      { token: "-O", description: "指定输出文件名" },
      { token: "-q", description: "安静模式" },
      { token: "-c", description: "断点续传" },
    ],
  },
  {
    name: "ping",
    description: "探测主机连通",
    flags: [
      { token: "-c", description: "发送指定次数后停止" },
      { token: "-i", description: "发包间隔秒数" },
    ],
  },
  {
    name: "tar",
    description: "打包或解包",
    flags: [
      { token: "-xzf", description: "解压 gzip 包" },
      { token: "-czf", description: "创建 gzip 包" },
      { token: "-tvf", description: "列出包内文件" },
    ],
  },
  {
    name: "git",
    description: "Git 版本控制",
    flags: [
      { token: "-C", description: "在指定目录执行" },
      { token: "--oneline", description: "单行显示提交" },
    ],
    subcommands: [
      { token: "status", description: "查看工作区状态" },
      { token: "add", description: "把变更加入暂存区" },
      { token: "commit", description: "提交暂存的变更" },
      { token: "push", description: "推送到远程" },
      { token: "pull", description: "拉取并合并远程" },
      { token: "log", description: "查看提交历史" },
      { token: "diff", description: "查看差异" },
      { token: "checkout", description: "切换分支或恢复文件" },
      { token: "branch", description: "列出或管理分支" },
      { token: "clone", description: "克隆仓库" },
    ],
  },
  {
    name: "docker",
    description: "容器引擎",
    flags: [],
    subcommands: [
      { token: "ps", description: "列出容器" },
      { token: "images", description: "列出镜像" },
      { token: "logs", description: "查看容器日志" },
      { token: "exec", description: "在容器里执行命令" },
      { token: "compose", description: "Compose 子命令" },
      { token: "stop", description: "停止容器" },
      { token: "rm", description: "删除容器" },
    ],
  },
  {
    name: "systemctl",
    description: "管理 systemd 服务",
    flags: [
      { token: "--user", description: "操作用户服务" },
      { token: "-l", description: "不截断输出" },
    ],
    subcommands: [
      { token: "status", description: "查看服务状态" },
      { token: "start", description: "启动服务" },
      { token: "stop", description: "停止服务" },
      { token: "restart", description: "重启服务" },
      { token: "enable", description: "开机自启" },
      { token: "disable", description: "取消开机自启" },
    ],
  },
  {
    name: "journalctl",
    description: "查看 systemd 日志",
    flags: [
      { token: "-u", description: "按单元过滤，如 -u nginx" },
      { token: "-f", description: "跟踪新日志" },
      { token: "-n", description: "显示最近 N 条" },
      { token: "--since", description: "从指定时间开始" },
    ],
  },
  {
    name: "sudo",
    description: "以管理员身份执行",
    flags: [
      { token: "-u", description: "指定运行用户" },
      { token: "-i", description: "登录该用户的 shell" },
      { token: "-E", description: "保留当前环境变量" },
    ],
  },
  {
    name: "awk",
    description: "按列处理文本",
    flags: [
      { token: "-F", description: "指定字段分隔符" },
      { token: "-v", description: "传入变量" },
    ],
  },
  {
    name: "sed",
    description: "流式编辑文本",
    flags: [
      { token: "-i", description: "直接改文件" },
      { token: "-n", description: "只打印显式输出" },
      { token: "-e", description: "追加一条脚本" },
    ],
  },
  {
    name: "vim",
    description: "文本编辑器",
    flags: [
      { token: "-R", description: "只读打开" },
      { token: "+n", description: "打开后跳到第 n 行" },
    ],
  },
  {
    name: "nano",
    description: "简易文本编辑器",
    flags: [{ token: "+", description: "打开后跳到指定行" }],
  },
  {
    name: "tmux",
    description: "终端复用",
    flags: [],
    subcommands: [
      { token: "ls", description: "列出会话" },
      { token: "attach", description: "接入已有会话" },
      { token: "new", description: "创建新会话" },
    ],
  },
];

const BY_NAME = new Map(COMMAND_SPECS.map((spec) => [spec.name, spec]));

export type OperandKind = "file" | "dir" | "log" | "text" | "archive" | "any";

export interface OperandSpec {
  kind: OperandKind;
  skipOperands: number;
  valueFlags: readonly string[];
}

const GIT_FILE_SUBCOMMANDS = new Set(["add", "rm", "checkout", "diff", "restore", "mv"]);

const OPERANDS: Record<string, OperandSpec> = {
  tail: { kind: "log", skipOperands: 0, valueFlags: ["-n", "-c", "--lines"] },
  head: { kind: "log", skipOperands: 0, valueFlags: ["-n", "-c", "--bytes"] },
  less: { kind: "text", skipOperands: 0, valueFlags: [] },
  more: { kind: "text", skipOperands: 0, valueFlags: [] },
  cat: { kind: "text", skipOperands: 0, valueFlags: [] },
  vim: { kind: "text", skipOperands: 0, valueFlags: [] },
  nano: { kind: "text", skipOperands: 0, valueFlags: [] },
  cd: { kind: "dir", skipOperands: 0, valueFlags: [] },
  ls: { kind: "any", skipOperands: 0, valueFlags: [] },
  du: { kind: "dir", skipOperands: 0, valueFlags: ["-d", "--max-depth"] },
  find: { kind: "dir", skipOperands: 0, valueFlags: ["-name", "-type", "-mtime", "-maxdepth"] },
  cp: { kind: "file", skipOperands: 0, valueFlags: [] },
  mv: { kind: "file", skipOperands: 0, valueFlags: [] },
  rm: { kind: "file", skipOperands: 0, valueFlags: [] },
  mkdir: { kind: "dir", skipOperands: 0, valueFlags: ["-m"] },
  chmod: { kind: "file", skipOperands: 1, valueFlags: [] },
  chown: { kind: "file", skipOperands: 1, valueFlags: [] },
  ln: { kind: "file", skipOperands: 0, valueFlags: [] },
  grep: { kind: "text", skipOperands: 1, valueFlags: ["-e", "-f", "-A", "-B", "-C", "-m"] },
  awk: { kind: "text", skipOperands: 1, valueFlags: ["-F", "-v"] },
  sed: { kind: "text", skipOperands: 1, valueFlags: ["-e"] },
  tar: { kind: "archive", skipOperands: 0, valueFlags: ["-f", "--file"] },
  scp: { kind: "file", skipOperands: 0, valueFlags: ["-P", "-i"] },
  rsync: { kind: "file", skipOperands: 0, valueFlags: ["-e"] },
};

export function specFor(command: string): CommandSpec | undefined {
  return BY_NAME.get(command);
}

/** What the current line wants as the next file/dir operand, if anything. */
export function operandSpecFor(tokens: readonly string[]): OperandSpec | null {
  const [first, second] = tokens;
  if (first === undefined) {
    return null;
  }
  if (first === "sudo" && second !== undefined && !second.startsWith("-")) {
    return operandSpecFor(tokens.slice(1));
  }
  if (first === "git" && second !== undefined && GIT_FILE_SUBCOMMANDS.has(second)) {
    return { kind: "file", skipOperands: 0, valueFlags: ["-C"] };
  }
  return OPERANDS[first] ?? null;
}

/** Programs whose name starts with the typed prefix, in catalog order. */
export function commandsMatching(prefix: string): CommandSpec[] {
  if (prefix === "") {
    return [];
  }
  const needle = prefix.toLowerCase();
  return COMMAND_SPECS.filter((spec) => spec.name.startsWith(needle));
}
