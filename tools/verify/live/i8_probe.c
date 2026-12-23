/*
 * Sound Zero — I8 attach probe (used by `tools/verify/live/test_i8_reject_live.sh`).
 *
 * Sends one attach message to the installed driver and prints the status it replies with.
 * Every probe carries a real shared-memory entry of the right size but a wrong protocol version,
 * so even a sender that passes the code-requirement check can never attach: it gets BUSY (the
 * app owns the device) or BAD_VERSION, never OK. The live app is never disturbed.
 *
 *   i8_probe attach      well-formed attach (except the version)
 *   i8_probe bad-magic   same message with a wrong magic number
 *
 * Prints one of OK REFUSED BUSY BAD_VERSION BAD_MESSAGE, or NO_SERVICE / NO_REPLY; exit 0 when
 * a reply arrived.
 */

#include "sz_shared_layout.h"

#include <mach/mach.h>
#include <mach/mach_vm.h>
#include <servers/bootstrap.h>
#include <stdio.h>
#include <string.h>

int main(int argc, char **argv) {
    const bool bad_magic = argc > 1 && strcmp(argv[1], "bad-magic") == 0;
    mach_port_t svc = MACH_PORT_NULL;
    if (bootstrap_look_up(bootstrap_port, SZ_SERVICE_NAME, &svc) != KERN_SUCCESS) {
        puts("NO_SERVICE");
        return 2;
    }
    const mach_vm_size_t size = mach_vm_round_page(sizeof(sz_shared_block_t));
    mach_vm_address_t addr = 0;
    memory_object_size_t esz = size;
    mach_port_t mem = MACH_PORT_NULL;
    if (mach_vm_allocate(mach_task_self(), &addr, size, VM_FLAGS_ANYWHERE) != KERN_SUCCESS ||
        mach_make_memory_entry_64(mach_task_self(), &esz, addr, VM_PROT_READ | VM_PROT_WRITE, &mem,
                                  MACH_PORT_NULL) != KERN_SUCCESS) {
        puts("NO_MEMORY");
        return 2;
    }
    sz_shared_block_t *blk = (sz_shared_block_t *)addr;
    blk->header.magic = SZ_SHARED_MAGIC;
    blk->header.version = SZ_PROTOCOL_VERSION;
    blk->header.ring_frames = SZ_RING_FRAMES;
    blk->header.channels = SZ_CHANNELS;

    mach_port_t rp = MACH_PORT_NULL;
    mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, &rp);
    sz_attach_msg_t m = {0};
    m.header.msgh_bits =
        MACH_MSGH_BITS_COMPLEX | MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, MACH_MSG_TYPE_MAKE_SEND_ONCE);
    m.header.msgh_size = sizeof(m);
    m.header.msgh_remote_port = svc;
    m.header.msgh_local_port = rp;
    m.body.msgh_descriptor_count = 1;
    m.memory.name = mem;
    m.memory.disposition = MACH_MSG_TYPE_COPY_SEND;
    m.memory.type = MACH_MSG_PORT_DESCRIPTOR;
    m.magic = bad_magic ? 0xDEADBEEFu : SZ_SHARED_MAGIC;
    m.size = (uint32_t)size;
    m.app_version = SZ_PROTOCOL_VERSION + 0x7F00u; /* never attaches, whatever I8 decides */

    sz_attach_reply_receive_t reply = {0};
    kern_return_t kr = mach_msg(&m.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT, sizeof(m), 0,
                                MACH_PORT_NULL, 2000, MACH_PORT_NULL);
    if (kr == KERN_SUCCESS) {
        kr = mach_msg(&reply.msg.header, MACH_RCV_MSG | MACH_RCV_TIMEOUT, 0, sizeof(reply), rp,
                      3000, MACH_PORT_NULL);
    }
    if (kr != KERN_SUCCESS || reply.msg.magic != SZ_SHARED_MAGIC) {
        puts("NO_REPLY");
        return 2;
    }
    static const char *const names[] = {"OK", "REFUSED", "BUSY", "BAD_VERSION", "BAD_MESSAGE"};
    const uint32_t st = reply.msg.status;
    puts(st < 5u ? names[st] : "UNKNOWN");
    return 0;
}
