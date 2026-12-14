#!/usr/bin/env bash
# ============================================================
#  NEC8 · PVE 精简版引导脚本（只跑 iStoreOS，不含 Win10）
#  用法：把本脚本拷到 PVE 宿主机，先 APPLY=0 体检，确认无误改 APPLY=1 再跑
#        bash nec8-pve-bootstrap.sh
#  设计原则：每步可跳过、每步有备份、失败不静默
# ============================================================
set -uo pipefail

########## 只需要改这一段 ##########
LAN_NIC="enx001122334455"        # USB 2.5G 网卡名，ip -br link 查
WAN_NIC="enp3s0"                 # I219 千兆，将来接光猫做 WAN
HOST_IP="192.168.110.200"        # PVE 管理地址
GW="192.168.110.1"               # 现在指向 Cudy，切完自动指向 iStoreOS
IMG="/root/istoreos-x86-64.img"  # 已 gunzip 的 iStoreOS 镜像
VMID=100
VM_RAM=2048
VM_CORES=4
VM_DISK_GB=16
BACKUP_NFS=""                    # 填 192.168.110.68 则挂飞牛做备份，留空跳过
APPLY=0                          # 0=只体检打印；1=真的执行
####################################

BK="/root/nec8-bootstrap-$(date +%F-%H%M)"
log(){ printf '\n\033[1;32m[%s]\033[0m %s\n' "$1" "$2"; }
warn(){ printf '\033[1;33m[!] %s\033[0m\n' "$1"; }
die(){ printf '\033[1;31m[x] %s\033[0m\n' "$1"; exit 1; }
run(){ if [ "$APPLY" = 1 ]; then eval "$@"; else printf '  (未执行) %s\n' "$*"; fi; }

# ---------- 1. 体检 ----------
log 1 "前置检查"
[ "$(id -u)" = 0 ] || die "必须 root 运行"
command -v pveversion >/dev/null || die "这不是 PVE 宿主机"
pveversion
ip link show "$LAN_NIC" >/dev/null 2>&1 || die "找不到 LAN 网卡 $LAN_NIC，先 ip -br link 确认"
ip link show "$WAN_NIC" >/dev/null 2>&1 || die "找不到 WAN 网卡 $WAN_NIC"
SPD=$(ethtool "$LAN_NIC" 2>/dev/null | awk '/Speed:/{print $2}')
echo "LAN $LAN_NIC 速率: ${SPD:-未知}"
[ "${SPD:-}" = "2500Mb/s" ] || warn "LAN 没协商到 2500Mb/s，先别继续（查芯片/线/USB3 口）"
[ -f "$IMG" ] || die "镜像不存在: $IMG"
echo "镜像大小: $(du -h "$IMG" | cut -f1)"
qm status "$VMID" >/dev/null 2>&1 && die "VM $VMID 已存在，脚本不覆盖，请先确认"
df -h /var/lib/vz | tail -1
echo "待创建: VM $VMID  iStoreOS  ${VM_CORES}vCPU/${VM_RAM}M/${VM_DISK_GB}G"

# ---------- 2. 备份 ----------
log 2 "备份现有配置"
run "mkdir -p $BK"
run "cp /etc/network/interfaces $BK/interfaces.bak"
run "tar czf $BK/etc-pve.tgz /etc/pve 2>/dev/null || true"
echo "备份目录: $BK"

# ---------- 3. 换源 ----------
log 3 "换国内源 + 升级"
if grep -q 'mirrors.ustc.edu.cn' /etc/apt/sources.list.d/debian.sources 2>/dev/null; then
  echo "  已是国内源，跳过"
else
  run "sed -i 's|http://ftp.debian.org/debian|https://mirrors.ustc.edu.cn/debian|g' /etc/apt/sources.list.d/debian.sources"
  run "echo 'deb https://mirrors.ustc.edu.cn/proxmox/debian/pve bookworm pve-no-subscription' > /etc/apt/sources.list.d/pve-no-sub.list"
  run "[ -f /etc/apt/sources.list.d/pve-enterprise.sources ] && mv /etc/apt/sources.list.d/pve-enterprise.sources $BK/pve-enterprise.disabled"
  run "apt-get update"
  run "apt-get -y full-upgrade"
fi

# ---------- 4. 网络 ----------
log 4 "重写 /etc/network/interfaces（LAN=USB 2.5G，WAN=I219 纯二层）"
cat > "$BK/interfaces.new" <<EOF
auto lo
iface lo inet loopback

auto $LAN_NIC
iface $LAN_NIC inet manual
    pre-up sleep 2
    post-up ethtool --set-eee \$IFACE eee off || true

auto vmbr0
iface vmbr0 inet static
    address $HOST_IP/24
    gateway $GW
    bridge-ports $LAN_NIC
    bridge-stp off
    bridge-fd 0

auto $WAN_NIC
iface $WAN_NIC inet manual

auto vmbr1
iface vmbr1 inet manual
    bridge-ports $WAN_NIC
    bridge-stp off
    bridge-fd 0
EOF
echo "新配置已生成: $BK/interfaces.new"
warn "执行后会丢 SSH（管理 IP 迁到 USB 桥），请在机器本地控制台跑本脚本"
run "cp $BK/interfaces.new /etc/network/interfaces"

# ---------- 5. 建 VM ----------
log 5 "创建 iStoreOS 虚拟机"
run "qm create $VMID --name iStoreOS --memory $VM_RAM --balloon 0 --cores $VM_CORES --cpu host \
  --net0 virtio,bridge=vmbr1,queues=4 --net1 virtio,bridge=vmbr0,queues=4 \
  --scsihw virtio-scsi-single --ostype l26 --agent enabled=1 --onboot 1"
run "qm importdisk $VMID '$IMG' local-lvm"
run "DISK=\$(qm config $VMID | awk '/^unused0:/{print \$2}'); qm set $VMID --scsi0 \"\$DISK,discard=on,ssd=1,iothread=1\""
run "qm resize $VMID scsi0 ${VM_DISK_GB}G || true"
run "qm set $VMID --boot order=scsi0"

# ---------- 6. 备份存储（可选） ----------
if [ -n "$BACKUP_NFS" ]; then
  log 6 "挂载飞牛 NFS 做备份"
  run "pvesm add nfs fnos-backup --server $BACKUP_NFS --export /vol1/pve-backup --content backup || true"
fi

# ---------- 7. 生效 ----------
log 7 "生效"
run "ifreload -a"
run "qm start $VMID"

cat <<EOF

================ 下一步 ================
1. iStoreOS 起来前它靠 Cudy 的 DHCP 拿地址：
   在 Cudy 后台的 DHCP 租约里找主机名 iStoreOS，或接显示器在 VM 控制台看 IP。
2. 进 LuCI 配 PPPoE（设备选 eth0 / WAN 侧）：账号 <your-broadband-pppoe-account>
3. LAN 设为 192.168.110.1、DHCP 池 .100–.199，然后先关 Cudy 的 DHCP，再插光猫线。
4. SQM 装 luci-app-sqm + sqm-scripts，500000/34000 + cake + overhead 8，
   并确认 flow_offloading=0。
5. 若 VM 起不来或网络异常，先去掉 net 参数里的 queues=4 再试。
回滚：cp $BK/interfaces.bak /etc/network/interfaces && ifreload -a
=======================================
EOF
log OK "结束（APPLY=$APPLY；设 APPLY=1 才会真改系统）"
