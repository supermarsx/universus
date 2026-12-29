-- Platform-wide customization. Visibility is controlled by /api/branding,
-- not the public balance settings, so a deployment can disable custom scripts.
INSERT INTO config_categories(category_name,display_name,description,sort_order)
VALUES ('branding','Site branding','Name, logo and visual identity of the player site.',68)
ON CONFLICT (category_name) DO NOTHING;
INSERT INTO config_parameters
 (category_id,parameter_key,parameter_name,description,data_type,current_value,
  default_value,is_public,is_editable)
SELECT category_id,'branding.' || field,label,help,'string','','',FALSE,TRUE
FROM config_categories CROSS JOIN (VALUES
 ('name','Site name','Plain text up to 64 characters. Leave empty to use Universus.'),
 ('logo','Site logo','Same-site path or embedded PNG, JPEG, GIF or WebP. Maximum 65,536 bytes including the data URL.'),
 ('accent','Accent colour','A six-digit hexadecimal colour beginning with #.'),
 ('theme','Default theme','Choose a built-in theme for players who have not selected their own.'),
 ('css','Custom styles','Player site CSS, up to 16 KiB. No external resources or imports.'),
 ('js','Custom script','Trusted player site JavaScript, up to 16 KiB. Requires explicit deployment authorization.')
) settings(field,label,help)
WHERE category_name='branding' ON CONFLICT(parameter_key) DO NOTHING;
