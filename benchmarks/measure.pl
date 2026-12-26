#!/usr/bin/env perl
# Run a benchmark binary with a timeout and record minimum wait4 maxrss (KiB).
# Multiple runs reduce scheduler/ASLR noise in the peak-RSS measurement.
use strict;
use warnings;

my ($bin, $rssfile, $timeout) = @ARGV;
die "usage: measure.pl <binary> <rss-file> [timeout-seconds]\n"
  unless defined $bin && defined $rssfile;
$timeout = 30 unless defined $timeout && $timeout =~ /^\d+$/ && $timeout > 0;

my $best;
for (my $run = 0; $run < 5; $run++) {
  my $pid = fork();
  die "measure.pl: fork failed: $!\n" unless defined $pid;
  if ($pid == 0) {
    open(STDIN, "<", "/dev/null") or exit 127;
    open(STDOUT, ">", "/dev/null") or exit 127;
    open(STDERR, ">", "/dev/null") or exit 127;
    exec($bin, $bin) or exit 127;
  }
  my $timed_out = 0;
  local $SIG{ALRM} = sub {
    $timed_out = 1;
    kill "KILL", $pid;
  };
  alarm $timeout;
  my $wstatus = "\0" x 4;
  my $rusage = "\0" x 144;
  my $ret;
  do {
    $ret = syscall(61, $pid, $wstatus, 0, $rusage); # wait4(pid, status, 0, rusage)
  } while ($ret < 0 && $!{EINTR});
  alarm 0;
  if ($ret < 0) {
    warn "measure.pl: wait4 failed: $!\n";
    exit 125;
  }
  my $status = unpack("i", $wstatus);
  if ($timed_out) {
    exit 124;
  }
  if (($status & 0x7f) != 0) {
    exit(128 + ($status & 0x7f));
  }
  my $code = ($status >> 8) & 0xff;
  exit $code if $code != 0;
  # Linux x86-64 struct rusage: ru_utime(16) + ru_stime(16) then ru_maxrss(long).
  my $maxrss = unpack("q", substr($rusage, 32, 8));
  $best = $maxrss if !defined $best || $maxrss < $best;
}
open(my $rf, ">", $rssfile) or die "measure.pl: cannot write '$rssfile': $!\n";
print $rf "$best\n";
close $rf;
exit 0;
