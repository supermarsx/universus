# The search behind check-public.sh, which explains it. Not meant to be called alone:
#
#   perl check-public.pl WORDS ALLOW [--files COMMIT]... [--checkout] [--name NAME]... -- REVISION...
#
# Prints where something was found and which rule it is, never what was found.
use strict;
use warnings;
use Digest::SHA q(sha256_hex);
use File::Temp;

my ($words_file, $allow_file) = splice @ARGV, 0, 2;
my (@trees, @names, $checkout);
while (@ARGV) {
    my $option = shift @ARGV;
    last if $option eq '--';
    if ($option eq '--files') { push @trees, shift @ARGV }
    elsif ($option eq '--name') { push @names, shift @ARGV }
    elsif ($option eq '--checkout') { $checkout = 1 }
    else { stop("unknown option") }
}
my @revisions = @ARGV;

sub stop { print STDERR "ERROR: $_[0]\n"; exit 2 }
binmode STDOUT;

# ── What is looked for ───────────────────────────────────────────
my @rules = (
    ['private key', qr/-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----|AGE-SECRET-KEY-(?:PQ-)?1[0-9A-Z]{20,}/],
    ['signed token', qr/\beyJ[\w-]{10,}\.eyJ[\w-]{10,}\.[\w-]{10,}/],
    ['provider key', qr/\b(?:[sr]k_(?:live|test)_\w{8,}|whsec_[\w+\/=]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_\w{20,}|glpat-[\w-]{20,}|(?:AKIA|ASIA)[0-9A-Z]{16}\b|AIza[\w-]{35}|xox[abeoprs]-[\w-]{10,}|sk-(?:ant-|proj-)?[\w-]{32,}|SG\.[\w-]{16,}\.[\w-]{16,}|npm_[A-Za-z0-9]{36}|dckr_pat_[\w-]{20,}|GOCSPX-[\w-]{20,})/],
    # A name such as X_TOKEN with a value that looks random; see looks_random.
    ['secret setting', qr/(?:PASSWORD|SECRET|TOKEN|PRIVATE_KEY|KEY_BASE64|_KEYS?|PEPPER)[A-Z0-9_]*["']?[ \t]*[=:][ \t]*["']?((?:[\w.-]+:)?[A-Za-z0-9+\/_=-]{24,})/],
    ['password in an address', qr/:\/\/[\w.%~-]*:([^\s\/\@:"'`<>\$\{\}\\]{12,})\@/],
    ['private IP address', qr/\b1(?:0(?:\.\d{1,3}){3}|92\.168(?:\.\d{1,3}){2}|72\.(?:1[6-9]|2\d|3[01])(?:\.\d{1,3}){2}|00\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7])(?:\.\d{1,3}){2})(?!\w|\.\d)/],
    ['private IP address', qr/\b[fF][cCdD][0-9a-fA-F]{2}:[0-9a-fA-F:]*:[0-9a-fA-F]+/],
    # Not the folders that every Windows has.
    ['path of a computer', qr/(?<![A-Za-z0-9])(?:[A-Za-z]:(?:\\{1,2}|\/)(?!Program|Windows)(?=[\w.])|\/(?:home|Users|root|(?:mnt\/)?[a-z]\/(?:Users|Projects))\/(?=[\w.]))(?:(?!["'`<>|*?()])[!-~])*/a],
);
my @file_rules = ('file that is kept private', 'file that this check cannot look into');
my $file_rule = qr{(?:^|/)(?:\.env(?!\.example$)(?:\.[^/]*)?|\.deploy\.local(?:/.*)?|secrets/.*|id_(?:rsa|dsa|ecdsa|ed25519)|\.netrc|\.pgpass|\.npmrc|[^/]*\.(?:pem|key|p12|pfx|jks|keystore|kdbx|ppk|jwt|age)|[^/]*backup[^/]*key\.txt)$}i;
my $closed_rule = qr{\.(?:zip|7z|rar|tar|gz|tgz|bz2|xz|zst|docx?|xlsx?|pptx?|pdf|sqlite3?|db|dump|har|pcapng?)$}i;
# People may keep their address to themselves; GitHub gives everybody one of these.
my $public_address = qr/(?:\@users\.noreply\.github\.com|^noreply\@(?:github|anthropic)\.com|\@[\w.-]*\bexample(?:\.\w+)?|\.(?:test|example|invalid))$/i;

sub looks_random {
    my ($value) = @_;
    $value =~ s/^[\w.-]+://;
    return 0 unless $value =~ /\d/ && $value =~ /[a-z]/i;
    my %count;
    $count{$_}++ for split //, $value;
    my $bits = 0;
    $bits -= $_ / length($value) * log($_ / length $value) / log 2 for values %count;
    return $bits >= ($value =~ /^[0-9a-f]+$/i ? 2.8 : 3.9);
}

# ── The words of the owner, and what is allowed ──────────────────
my @words;
open my $list, '<', $words_file or stop("the list of private words cannot be read");
while (my $line = <$list>) {
    $line =~ s/^\xEF\xBB\xBF// if $. == 1;
    $line =~ s/\s+$//;
    next if $line =~ /^\s*(?:#|$)/;
    my $pattern = eval { local $SIG{__WARN__} = sub { }; qr/$line/i }
        or stop("line $. of the list of private words is not a valid pattern");
    stop("line $. of the list of private words matches everything") if '' =~ $pattern;
    # Many times faster in a text of small letters, where that finds the same.
    push @words, ["private word, line $. of the list", $pattern, $line =~ /[A-Z]/ ? undef : qr/$line/];
}
close $list;
@words or stop("the list of private words has no entry");

my @allowed;
open $list, '<', $allow_file or stop("the allow list cannot be read");
while (my $line = <$list>) {
    $line =~ s/\r?\n$//;
    next if $line =~ /^(?:#|$)/;
    my ($rule, $path, $value, $reason) = split /\s{2,}/, $line;
    stop("line $. of the allow list needs rule, file, value and reason, with two spaces between them")
        unless ($reason // '') =~ /\w.{9,}/;
    stop("line $. of the allow list names no rule") unless grep { $_ eq $rule } @file_rules, map { $_->[0] } @rules;
    push @allowed, [$rule, $path, $value =~ /^sha256:(.+)/ ? $1 : undef, qr/^(?:$value)$/];
}
close $list;

sub is_allowed {
    my ($rule, $path, $found) = @_;
    for my $entry (@allowed) {
        next unless $entry->[0] eq $rule && $entry->[1] eq $path;
        return 1 if defined $entry->[2] ? sha256_hex($found) eq $entry->[2] : $found =~ $entry->[3];
    }
    return 0;
}

# ── Searching ────────────────────────────────────────────────────
my (%seen, @found);

# A file name can hold a secret too, so the names that are printed are covered.
sub covered {
    my ($text) = @_;
    $text =~ s/$_->[1]/***/g for @words, grep { $_->[0] ne 'secret setting' } @rules;
    $text =~ s/[^\x20-\x7E]/?/g;
    return $text;
}

sub report {
    my ($where, $rule) = @_;
    push @found, "$where: $rule" unless $seen{"$where: $rule"}++;
}

# $lines: the line number of each line of $text, if they do not count from 1.
sub search {
    my ($where, $path, $text, $lines) = @_;
    # Text in UTF-16 is then readable enough. In a picture any few letters can look
    # like the beginning of a path by chance.
    my $binary = $text =~ tr/\0//d;
    my $line_at = sub {
        my $index = substr($text, 0, $_[0]) =~ tr/\n//;
        return $lines ? $lines->[$index] : $index + 1;
    };
    for my $rule (@rules) {
        my ($name, $pattern) = @$rule;
        while ($text =~ /$pattern/g) {
            my ($at, $found, $value) = ($-[0], $&, $1);
            next if $name eq 'secret setting' && !looks_random($value);
            next if $binary && $name eq 'path of a computer' && length $found < 12;
            next if is_allowed($name, $path, $found);
            report("$where:" . $line_at->($at), $name);
        }
    }
    (my $small = $text) =~ tr/A-Z/a-z/;
    for my $word (@words) {
        next if $word->[2] && $small !~ $word->[2];
        while ($text =~ /$word->[1]/g) {
            report("$where:" . $line_at->($-[0]), $word->[0]);
        }
    }
}

sub search_name {
    my ($where, $path) = @_;
    report($where, $file_rules[0]) if $path =~ $file_rule && !is_allowed($file_rules[0], $path, $path);
    report($where, $file_rules[1]) if $path =~ $closed_rule && !is_allowed($file_rules[1], $path, $path);
    for my $rule (@words, @rules) {
        report($where, "$rule->[0], in the file name") if $rule->[0] ne 'secret setting' && $path =~ $rule->[1];
    }
}

sub search_plain {
    my ($where, $text) = @_;
    search($where, '', $text);
    while ($text =~ /([\w.+-]+(?:\[bot\])?\@[\w-]+(?:\.[\w-]+)+)/g) {
        report($where, 'mail address of a person') unless $1 =~ $public_address;
    }
}

sub git {
    my @command = ('git', '-c', 'core.quotePath=false', '-c', 'log.showSignature=false', @_);
    open my $pipe, '-|', @command or stop("git cannot be started");
    binmode $pipe;
    return $pipe;
}
sub finish { close $_[0] or stop("git $_[1] failed") }

search_plain('the name of what is uploaded', $_) for @names;

# Every file as it would be uploaded.
my $files = 0;
for my $tree (@trees) {
    local $/ = "\0";
    my @blobs;
    my $pipe = git('ls-tree', '-r', '-z', '--full-tree', $tree);
    while (<$pipe>) {
        chomp;
        my ($type, $id, $path) = /^\d+ (\w+) (\w+)\t(.*)$/s or stop("git ls-tree answered something else");
        search_name(covered($path), $path);
        push @blobs, [$id, $path] if $type eq 'blob';
    }
    finish($pipe, 'ls-tree');
    $/ = "\n";
    my $ids = File::Temp->new;
    print $ids map { "$_->[0]\n" } @blobs;
    close $ids;
    open my $saved, '<&', \*STDIN or stop("no standard input");
    open STDIN, '<', "$ids" or stop("a temporary file cannot be read");
    $pipe = git('cat-file', '--batch');
    for my $blob (@blobs) {
        my ($size) = (<$pipe> // '') =~ /^\w+ blob (\d+)$/ or stop("git cat-file answered something else");
        my $text = '';
        read($pipe, $text, $size) == $size or stop("git cat-file ended early") if $size;
        read $pipe, my $end, 1;
        search(covered($blob->[1]), $blob->[1], $text);
        $files++;
    }
    finish($pipe, 'cat-file');
    open STDIN, '<&', $saved;
}

# What is changed here and in no commit yet.
if ($checkout) {
    local $/ = "\0";
    my %paths;
    for my $list (['diff', '--name-only', '--no-renames', '--diff-filter=d', '-z', 'HEAD'],
        ['ls-files', '--others', '--exclude-standard', '-z']) {
        my $pipe = git(@$list);
        while (<$pipe>) { chomp; $paths{$_} = 1 }
        finish($pipe, $list->[0]);
    }
    for my $path (sort keys %paths) {
        search_name('not committed: ' . covered($path), $path);
        next if -d $path;
        open my $file, '<:raw', $path or stop("a changed file cannot be read");
        local $/;
        search('not committed: ' . covered($path), $path, <$file> // '');
        $files++;
    }
}

# Every line that a new commit adds, even if a later one takes it away again: it
# stays in the history. -c shows what a merge adds that none of its parents has.
my $commits = 0;
if (@revisions) {
    my $pipe = git('log', '-c', '-p', '-U0', '--text', '--no-renames', '--no-color', '--no-ext-diff', '--no-textconv',
        '--src-prefix=a/', '--dst-prefix=b/', '--format=%x01%H%x00%an%x00%ae%x00%cn%x00%ce%x00%B%x02', @revisions, '--');
    my ($commit, $path, $text, @lines, $number, $columns) = ('', undef, '');
    my $flush = sub {
        search("commit $commit: " . covered($path), $path, $text, [@lines]) if defined $path && $text ne '';
        ($text, @lines, $columns) = ('');
        $path = undef;
    };
    while (my $line = <$pipe>) {
        if ($line =~ /^\x01/) {
            $flush->();
            until ($line =~ /\x02$/) { $line .= <$pipe> // stop("git log ended early") }
            my ($id, @people) = split /\0/, substr($line, 1), 6;
            my $message = pop @people;
            $commit = substr $id, 0, 12;
            $commits++;
            search_plain("commit $commit: author", join "\n", @people);
            search_plain("commit $commit: message", $message);
        } elsif ($line =~ /^diff --(?:git a\/(.*) b\/\1|(?:combined|cc) (.*))$/) {
            my $name = $1 // $2;
            $flush->();
            $path = $name;
            search_name("commit $commit: " . covered($path), $path);
        } elsif ($line =~ /^diff --/) {
            stop("a name in commit $commit cannot be read");
        } elsif ($line =~ /^(\@{2,}) .*?\+(\d+)(?:,\d+)? \@/) {
            ($columns, $number) = (length($1) - 1, $2);
        } elsif ($columns && $line =~ /^[ +\\-]/) {
            my $signs = substr $line, 0, $columns;
            next if $signs =~ /[-\\]/;
            if ($signs =~ /\+/) { $text .= substr $line, $columns; push @lines, $number }
            $number++;
        }
    }
    $flush->();
    finish($pipe, 'log');
}

my $limit = 100;
print "$_\n" for @found > $limit ? @found[0 .. $limit - 1] : @found;
print '... and ', @found - $limit, " more\n" if @found > $limit;
print "$files files and $commits new commits, ", scalar @found, " findings\n";
exit(@found ? 1 : 0);
