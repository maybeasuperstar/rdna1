use strict;
my ($dis,$out)=@ARGV;
open my $f,'<',$dis or die; local $/; my $t=<$f>; close $f;
my ($n)=$t=~/%UserData = type \{ \[(\d+) x i32\] \}/; $n//=0;
my @p;
push @p,"RootConstants(num32BitConstants=$n, b0, space=0)" if $n;
my %cbv; while($t=~/^;\s+cbuffer\s+NA\s+NA\s+CB\d+\s+cb(\d+),space1\s+1/mg){$cbv{$1}=1}
push @p,"CBV(b$_, space=1, flags=DATA_VOLATILE)" for sort {$a<=>$b} keys %cbv;
my %srv; while($t=~/^;\s+\S*\s+\S+\s+\S+\s+\S+\s+\S+\s+t(\d+),space1/mg){$srv{$1}=1}
push @p,"SRV(t$_, space=1, flags=DATA_VOLATILE)" for sort {$a<=>$b} keys %srv;
my %uav; while($t=~/^;\s+\S*\s+\S+\s+\S+\s+\S+\s+\S+\s+u(\d+),space1/mg){$uav{$1}=1}
push @p,"UAV(u$_, space=1, flags=DATA_VOLATILE)" for sort {$a<=>$b} keys %uav;
my @s; while($t=~/^;\s+sampler\s+NA\s+NA\s+S\d+\s+s(\d+)\s+1/mg){push @s,$1}
push @p,"StaticSampler(s$_)" for @s;
my $flags="CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED";
$flags.=" | SAMPLER_HEAP_DIRECTLY_INDEXED" if $t=~/createHandleFromHeap\(i32 218, i32 [^,]+, i1 true/;
open my $o,'>',$out or die;
print $o "#define RS \"RootFlags($flags), ".join(", ",@p)."\"\n";
