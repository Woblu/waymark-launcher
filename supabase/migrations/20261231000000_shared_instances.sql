-- Shared instances: one player owns the instance, and the players they let in get its
-- updates. What's in it is one file in the private `shared` bucket. That file names the
-- mods that are on a store and only holds the ones that aren't, along with the configs
-- the owner chose.
--
-- As with the rest, no table has a policy. The bucket does, because files don't go
-- through functions: an owner can use their own folder there, and the players they let
-- in can read the file that's current. Files are named owner/instance/random.

create table public.shared_instances (
  id uuid primary key default gen_random_uuid(),
  owner uuid not null references public.profiles (id) on delete cascade,
  name text not null check (char_length(name) between 1 and 80),
  minecraft text not null default '' check (char_length(minecraft) <= 40),
  loader text not null default '' check (char_length(loader) <= 40),
  -- Null until the first upload is finished.
  file text,
  sha256 text check (sha256 ~ '^[0-9a-f]{64}$'),
  revision integer not null default 0,
  updated_at timestamptz not null default now(),
  created_at timestamptz not null default now()
);
create index shared_instances_owner on public.shared_instances (owner);

create table public.shared_members (
  instance uuid not null references public.shared_instances (id) on delete cascade,
  player uuid not null references public.profiles (id) on delete cascade,
  -- False while the invitation waits for an answer.
  joined boolean not null default false,
  created_at timestamptz not null default now(),
  primary key (instance, player)
);
create index shared_members_player on public.shared_members (player);

create table public.shared_codes (
  code text primary key,
  instance uuid not null references public.shared_instances (id) on delete cascade,
  uses_left integer not null,
  expires_at timestamptz not null
);
create index shared_codes_instance on public.shared_codes (instance);

-- Tries at codes, so nobody can go through them all.
create table public.shared_code_tries (
  player uuid not null references public.profiles (id) on delete cascade,
  created_at timestamptz not null default now()
);
create index shared_code_tries_player on public.shared_code_tries (player, created_at);

-- Kept for a day to count them, even once the file is used or its instance is gone.
create table public.shared_uploads (
  file text primary key,
  instance uuid references public.shared_instances (id) on delete set null,
  owner uuid not null references public.profiles (id) on delete cascade,
  sha256 text not null check (sha256 ~ '^[0-9a-f]{64}$'),
  used boolean not null default false,
  created_at timestamptz not null default now()
);
create index shared_uploads_owner on public.shared_uploads (owner, created_at);

-- Read in the dashboard. A report outlives the instance it's about.
create table public.shared_reports (
  id uuid primary key default gen_random_uuid(),
  instance uuid,
  instance_name text not null,
  owner uuid references public.profiles (id) on delete set null,
  reporter uuid references public.profiles (id) on delete set null,
  file text,
  reason text not null check (char_length(reason) between 1 and 1000),
  created_at timestamptz not null default now()
);

alter table public.shared_instances enable row level security;
alter table public.shared_members enable row level security;
alter table public.shared_codes enable row level security;
alter table public.shared_code_tries enable row level security;
alter table public.shared_uploads enable row level security;
alter table public.shared_reports enable row level security;

insert into storage.buckets (id, name, public, file_size_limit)
  values ('shared', 'shared', false, 50 * 1024 * 1024);

-- Whether the signed-in player owns a shared instance.
create function public.owns_shared(shared uuid) returns boolean
language sql stable security definer set search_path = ''
as $$
  select exists (select 1 from public.shared_instances where id = shared and owner = auth.uid());
$$;

-- An upload has to be asked for first, with `share_upload`.
create function public.may_upload_shared(path text) returns boolean
language sql stable security definer set search_path = ''
as $$
  select exists (
    select 1 from public.shared_uploads
    where file = path and owner = auth.uid() and instance is not null and not used
      and created_at > now() - interval '1 hour'
  );
$$;

create function public.may_read_shared(path text) returns boolean
language sql stable security definer set search_path = ''
as $$
  select split_part(path, '/', 1) = auth.uid()::text or exists (
    select 1 from public.shared_instances s
    join public.shared_members m on m.instance = s.id
    where s.file = path and m.player = auth.uid()
  );
$$;

create policy "owners add files they asked to add" on storage.objects
  for insert to authenticated
  with check (bucket_id = 'shared' and public.may_upload_shared(name));
create policy "owners and members read" on storage.objects
  for select to authenticated
  using (bucket_id = 'shared' and public.may_read_shared(name));
create policy "owners remove their files" on storage.objects
  for delete to authenticated
  using (bucket_id = 'shared' and split_part(name, '/', 1) = auth.uid()::text);

create function public.shared_overview() returns jsonb
language plpgsql stable security definer set search_path = ''
as $$
declare
  me uuid := auth.uid();
begin
  if me is null then
    raise exception 'signed_out';
  end if;
  return jsonb_build_object(
    'owned', coalesce((
      select jsonb_agg(jsonb_build_object(
        'id', s.id,
        'name', s.name,
        'revision', s.revision,
        'updatedAt', s.updated_at,
        'members', coalesce((
          select jsonb_agg(jsonb_build_object('id', p.id, 'username', p.username::text, 'joined', m.joined) order by p.username)
          from public.shared_members m join public.profiles p on p.id = m.player
          where m.instance = s.id
        ), '[]'::jsonb)
      ) order by s.created_at)
      from public.shared_instances s
      where s.owner = me
    ), '[]'::jsonb),
    'joined', coalesce((
      select jsonb_agg(jsonb_build_object(
        'id', s.id, 'name', s.name, 'owner', p.username::text, 'ownerId', p.id, 'minecraft', s.minecraft,
        'loader', s.loader, 'revision', s.revision, 'updatedAt', s.updated_at, 'accepted', m.joined
      ) order by m.created_at desc)
      from public.shared_members m
      join public.shared_instances s on s.id = m.instance
      join public.profiles p on p.id = s.owner
      where m.player = me and s.file is not null
    ), '[]'::jsonb)
  );
end;
$$;

create function public.share_start(title text) returns uuid
language plpgsql security definer set search_path = ''
as $$
declare
  me uuid := auth.uid();
  made uuid;
begin
  if me is null then
    raise exception 'signed_out';
  end if;
  -- One at a time for each player, so two at once can't both fit under the limit.
  perform 1 from public.profiles where id = me for update;
  -- One that never finished its first upload isn't worth keeping.
  delete from public.shared_instances where owner = me and file is null and created_at < now() - interval '1 hour';
  if (select count(*) from public.shared_instances where owner = me) >= 10 then
    raise exception 'too_many_shared';
  end if;
  insert into public.shared_instances (owner, name) values (me, left(title, 80)) returning id into made;
  return made;
end;
$$;

-- Files in the player's folder that nothing uses any more. The app removes them.
create function public.share_leftovers() returns setof text
language sql stable security definer set search_path = ''
as $$
  select o.name from storage.objects o
  where o.bucket_id = 'shared'
    and split_part(o.name, '/', 1) = auth.uid()::text
    and not exists (select 1 from public.shared_instances s where s.file = o.name)
    and not exists (
      select 1 from public.shared_uploads u
      where u.file = o.name and u.instance is not null and not u.used
        and u.created_at > now() - interval '1 hour'
    );
$$;

-- Says where to put a new version. It isn't anyone's current one until `share_publish`.
create function public.share_upload(shared uuid, hash text) returns text
language plpgsql security definer set search_path = ''
as $$
declare
  me uuid := auth.uid();
  path text;
begin
  perform 1 from public.profiles where id = me for update;
  if not public.owns_shared(shared) then
    raise exception 'no_access';
  end if;
  if (select count(*) from public.shared_uploads where owner = me and created_at > now() - interval '1 day') >= 40 then
    raise exception 'too_many_uploads';
  end if;
  if (select coalesce(sum((o.metadata ->> 'size')::bigint), 0) from storage.objects o
      where o.bucket_id = 'shared' and split_part(o.name, '/', 1) = me::text) > 200 * 1024 * 1024 then
    raise exception 'too_much_shared';
  end if;
  delete from public.shared_uploads where owner = me and created_at < now() - interval '1 day';
  path := me::text || '/' || shared::text || '/' || gen_random_uuid()::text;
  insert into public.shared_uploads (file, instance, owner, sha256) values (path, shared, me, hash);
  return path;
end;
$$;

-- Makes an uploaded file the current version, and returns its number.
create function public.share_publish(path text, title text, game text, with_loader text) returns integer
language plpgsql security definer set search_path = ''
as $$
declare
  upload public.shared_uploads%rowtype;
  number integer;
begin
  select * into upload from public.shared_uploads where file = path and owner = auth.uid() and not used;
  if not found or not exists (select 1 from storage.objects where bucket_id = 'shared' and name = path) then
    raise exception 'no_access';
  end if;
  update public.shared_instances
    set file = path, sha256 = upload.sha256, revision = revision + 1, updated_at = now(),
        name = left(title, 80), minecraft = left(game, 40), loader = left(with_loader, 40)
    where id = upload.instance and owner = auth.uid()
    returning revision into number;
  if number is null then
    raise exception 'no_access';
  end if;
  -- Whatever was there before has no use now, so `share_leftovers` can name it.
  update public.shared_uploads set used = true where instance = upload.instance;
  return number;
end;
$$;

-- The current version, for its owner and for anyone let in or invited.
create function public.shared_file(shared uuid) returns jsonb
language plpgsql stable security definer set search_path = ''
as $$
declare
  found_file jsonb;
begin
  select jsonb_build_object('file', s.file, 'sha256', s.sha256, 'revision', s.revision, 'name', s.name, 'owner', p.username::text)
    into found_file
    from public.shared_instances s join public.profiles p on p.id = s.owner
    where s.id = shared and s.file is not null and (
      s.owner = auth.uid()
      or exists (select 1 from public.shared_members m where m.instance = s.id and m.player = auth.uid())
    );
  if found_file is null then
    raise exception 'no_access';
  end if;
  return found_file;
end;
$$;

-- Lets a player in, once there's room. Used by invitations and codes alike.
create function public.add_shared_member(shared uuid, who uuid, accepted boolean) returns void
language plpgsql security definer set search_path = ''
as $$
begin
  perform 1 from public.shared_instances where id = shared for update;
  if not exists (select 1 from public.shared_members where instance = shared and player = who)
    and (select count(*) from public.shared_members where instance = shared) >= 50 then
    raise exception 'shared_full';
  end if;
  insert into public.shared_members (instance, player, joined) values (shared, who, accepted)
    on conflict (instance, player) do update set joined = public.shared_members.joined or excluded.joined;
end;
$$;

-- Only friends can be invited by name. Anyone else can be given a code.
create function public.share_invite(shared uuid, friend uuid) returns void
language plpgsql security definer set search_path = ''
as $$
declare
  me uuid := auth.uid();
begin
  if not public.owns_shared(shared) then
    raise exception 'no_access';
  end if;
  if not exists (
    select 1 from public.friendships
    where accepted and ((requester = me and addressee = friend) or (requester = friend and addressee = me))
  ) then
    raise exception 'not_friends';
  end if;
  perform public.add_shared_member(shared, friend, false);
end;
$$;

-- A new code replaces the one before it.
create function public.share_make_code(shared uuid, days integer, uses integer) returns jsonb
language plpgsql security definer set search_path = ''
as $$
declare
  letters constant text := 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';
  bytes bytea := decode(replace(gen_random_uuid()::text || gen_random_uuid()::text, '-', ''), 'hex');
  made text := '';
  ends timestamptz := now() + make_interval(days => least(greatest(days, 1), 7));
begin
  if not public.owns_shared(shared) then
    raise exception 'no_access';
  end if;
  -- Bytes 6 and 8 of a UUID have fixed bits, so only its last bytes are used.
  foreach days in array array[10, 11, 12, 13, 14, 15, 26, 27, 28, 29, 30, 31] loop
    made := made || substr(letters, get_byte(bytes, days) % 32 + 1, 1);
  end loop;
  delete from public.shared_codes where instance = shared or expires_at < now();
  insert into public.shared_codes (code, instance, uses_left, expires_at)
    values (made, shared, least(greatest(uses, 1), 50), ends);
  return jsonb_build_object('code', made, 'expiresAt', ends);
end;
$$;

-- What a code is for. Using it lets the player in, waiting for them to look and accept.
-- A wrong code gives null instead of an error, which would take back the count of tries.
create function public.share_use_code(given text) returns uuid
language plpgsql security definer set search_path = ''
as $$
declare
  me uuid := auth.uid();
  found_code public.shared_codes%rowtype;
  owner_id uuid;
begin
  if me is null then
    raise exception 'signed_out';
  end if;
  perform 1 from public.profiles where id = me for update;
  delete from public.shared_code_tries where created_at < now() - interval '1 day';
  if (select count(*) from public.shared_code_tries where player = me and created_at > now() - interval '1 hour') >= 20 then
    raise exception 'too_many_tries';
  end if;
  insert into public.shared_code_tries (player) values (me);
  select * into found_code from public.shared_codes
    where code = given and uses_left > 0 and expires_at > now() for update;
  if not found then
    return null;
  end if;
  select owner into owner_id from public.shared_instances where id = found_code.instance and file is not null;
  if owner_id is null or public.is_blocked(me, owner_id) then
    return null;
  end if;
  if owner_id = me or exists (select 1 from public.shared_members where instance = found_code.instance and player = me) then
    return found_code.instance;
  end if;
  perform public.add_shared_member(found_code.instance, me, false);
  update public.shared_codes set uses_left = uses_left - 1 where code = found_code.code;
  return found_code.instance;
end;
$$;

create function public.share_accept(shared uuid) returns void
language sql security definer set search_path = ''
as $$
  update public.shared_members set joined = true where instance = shared and player = auth.uid();
$$;

-- Declining and leaving are the same thing.
create function public.share_leave(shared uuid) returns void
language sql security definer set search_path = ''
as $$
  delete from public.shared_members where instance = shared and player = auth.uid();
$$;

-- The code goes too, or the player could use it to come straight back.
create function public.share_remove(shared uuid, member uuid) returns void
language sql security definer set search_path = ''
as $$
  delete from public.shared_members where instance = shared and player = member and public.owns_shared(shared);
  delete from public.shared_codes where instance = shared and public.owns_shared(shared);
$$;

create function public.share_stop(shared uuid) returns void
language sql security definer set search_path = ''
as $$
  delete from public.shared_instances where id = shared and owner = auth.uid();
$$;

create function public.share_report(shared uuid, why text) returns void
language plpgsql security definer set search_path = ''
as $$
declare
  me uuid := auth.uid();
  about public.shared_instances%rowtype;
begin
  select s.* into about from public.shared_instances s
    join public.shared_members m on m.instance = s.id
    where s.id = shared and m.player = me;
  if not found then
    raise exception 'no_access';
  end if;
  if (select count(*) from public.shared_reports where reporter = me and created_at > now() - interval '1 day') >= 10 then
    raise exception 'too_many_reports';
  end if;
  insert into public.shared_reports (instance, instance_name, owner, reporter, file, reason)
    values (shared, about.name, about.owner, me, about.file, left(why, 1000));
end;
$$;

-- Blocking someone also ends sharing between the two.
create function public.block_ends_sharing() returns trigger
language plpgsql security definer set search_path = ''
as $$
begin
  delete from public.shared_members m using public.shared_instances s
    where s.id = m.instance and (
      (s.owner = new.blocker and m.player = new.blocked) or (s.owner = new.blocked and m.player = new.blocker)
    );
  return new;
end;
$$;
create trigger on_block after insert on public.blocks
  for each row execute function public.block_ends_sharing();

revoke execute on function public.block_ends_sharing() from public, anon, authenticated;
revoke execute on function public.add_shared_member(uuid, uuid, boolean) from public, anon, authenticated;

do $$
declare
  name text;
begin
  foreach name in array array[
    'owns_shared(uuid)', 'may_upload_shared(text)', 'may_read_shared(text)',
    'shared_overview()', 'share_start(text)', 'share_leftovers()', 'share_upload(uuid, text)',
    'share_publish(text, text, text, text)', 'shared_file(uuid)', 'share_invite(uuid, uuid)',
    'share_make_code(uuid, integer, integer)', 'share_use_code(text)', 'share_accept(uuid)',
    'share_leave(uuid)', 'share_remove(uuid, uuid)', 'share_stop(uuid)', 'share_report(uuid, text)'
  ] loop
    execute format('revoke execute on function public.%s from public, anon', name);
    execute format('grant execute on function public.%s to authenticated', name);
  end loop;
end;
$$;
